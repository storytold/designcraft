//! Which issues a page range lists, and how many of each kind a row limit leaves.

use std::collections::{BTreeMap, HashMap, HashSet};

use designcraft_compose::Cache;
use designcraft_doc::page_range::{PageNumbering, resolve_page_range};
use designcraft_doc::{Document, ItemId, SpreadRef};
use serde::Serialize;

use super::objects::{Object, walk_objects};
use super::scope::{is_on, with_stroke};
use super::{Issue, Scope, info};

/// The pages `text` names (0-based) in `d`, as the Print dialog reads a range. `None` is every
/// page: empty text or `all`. The error is a sentence.
pub fn read_range(d: &Document, text: &str, numbering: PageNumbering) -> Result<Option<Vec<usize>>, String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    match resolve_page_range(Some(d), text, d.page_count(), numbering) {
        Ok(pages) if pages.is_empty() => Err(format!("`{text}` names no page")),
        Ok(pages) => Ok(Some(pages)),
        Err(e) => Err(e.to_string()),
    }
}

/// The document pages an object belongs to.
#[derive(Clone, Default)]
struct ItsPages {
    /// Those it touches or, on a parent page, those that show it.
    shown: Vec<usize>,
    /// Those based on its parent page that hide parent objects.
    hidden: Vec<usize>,
    on_parent: bool,
}

/// The pages of the objects `issues` name. An object anchored in text has those of the frame that
/// shows it; one no frame shows has none and is left out.
fn pages_of_items(d: &Document, cache: &Cache, issues: &[Issue]) -> HashMap<ItemId, ItsPages> {
    let mut wanted: HashSet<ItemId> = issues.iter().filter_map(|i| i.item.map(ItemId)).collect();
    if wanted.is_empty() {
        return HashMap::new();
    }
    let mut anchored = wanted.clone();
    super::walk_items(d, &mut |_, it, _| {
        anchored.remove(&it.id);
    });
    // The frame on the spread or parent page of each object in text.
    let mut frames: HashMap<ItemId, ItemId> = HashMap::new();
    if !anchored.is_empty() {
        walk_objects(d, cache, &mut |placed| {
            if let Object::Item(it) = placed.object
                && placed.in_text
                && let Some(outer) = placed.within
            {
                let frame = frames.get(&outer).copied().unwrap_or(outer);
                frames.insert(it.id, frame);
            }
        });
        frames.retain(|id, _| anchored.contains(id));
        wanted.extend(frames.values().copied());
    }
    let mut out = on_parents(d, &wanted);
    super::walk_items(d, &mut |at, it, parent| {
        let SpreadRef::Doc(si) = at else { return };
        let Some(sp) = d.spreads.get(si).filter(|_| wanted.contains(&it.id)) else { return };
        let (first, bounds) = (d.first_page_of_spread(si), with_stroke(it, parent));
        let touched = sp.pages.iter().enumerate().filter(|(_, page)| is_on(bounds, page.bounds())).map(|(i, _)| first + i);
        out.insert(it.id, ItsPages { shown: touched.collect(), ..ItsPages::default() });
    });
    for (id, frame) in frames {
        if let Some(pages) = out.get(&frame).cloned() {
            out.insert(id, pages);
        }
    }
    out
}

/// The pages of those of `wanted` that are on a parent page.
fn on_parents(d: &Document, wanted: &HashSet<ItemId>) -> HashMap<ItemId, ItsPages> {
    let mut out: HashMap<ItemId, ItsPages> = HashMap::new();
    // By parent page, for the pages that hide its objects.
    let mut by_parent: BTreeMap<(usize, usize), Vec<ItemId>> = BTreeMap::new();
    for (pi, sp) in d.parents.iter().enumerate() {
        for it in &sp.items {
            let page = sp.page_at_x(it.bounds().center().x).unwrap_or(0);
            it.walk(&mut |it| {
                if wanted.contains(&it.id) {
                    out.insert(it.id, ItsPages { on_parent: true, ..ItsPages::default() });
                    by_parent.entry((pi, page)).or_default().push(it.id);
                }
            });
        }
    }
    if out.is_empty() {
        return out;
    }
    let mut at = 0;
    for (si, sp) in d.spreads.iter().enumerate() {
        for (pi, page) in sp.pages.iter().enumerate() {
            if page.show_parent_items {
                for shown in d.shown_parent_items(SpreadRef::Doc(si), pi) {
                    shown.item.walk(&mut |it| {
                        if let Some(on) = out.get_mut(&it.id) {
                            on.shown.push(at);
                        }
                    });
                }
            } else {
                for id in d.shown_parent_pages(SpreadRef::Doc(si), pi).iter().filter_map(|p| by_parent.get(p)).flatten() {
                    if let Some(on) = out.get_mut(id) {
                        on.hidden.push(at);
                    }
                }
            }
            at += 1;
        }
    }
    out
}

/// Drops the issues of parent page objects no page shows, those anchored in text there included.
/// With nonprinting objects in `scope`, one that is only hidden (Hide Parent Items) stays.
pub(super) fn retain_shown_parent_items(d: &Document, cache: &Cache, scope: Scope, issues: &mut Vec<Issue>) {
    let pages = pages_of_items(d, cache, issues);
    issues.retain(|i| {
        let on = i.item.and_then(|id| pages.get(&ItemId(id)));
        on.is_none_or(|on| !on.on_parent || !on.shown.is_empty() || (scope.non_printing && !on.hidden.is_empty()))
    });
}

/// Whether a list limited to `pages` (0-based) has each of `issues`: those of an object that is on
/// one of the pages (it touches it, or the page shows its parent page), those of one of the pages
/// that name no object, and those that belong to no page.
pub fn listed(d: &Document, cache: &Cache, issues: &[Issue], pages: &[usize]) -> Vec<bool> {
    let mut wanted = vec![false; d.page_count()];
    for page in pages {
        if let Some(w) = wanted.get_mut(*page) {
            *w = true;
        }
    }
    let on = |page: &usize| wanted.get(*page).copied().unwrap_or(false);
    let items = pages_of_items(d, cache, issues);
    issues
        .iter()
        .map(|i| match i.item.and_then(|id| items.get(&ItemId(id))) {
            Some(its) if !its.shown.is_empty() => its.shown.iter().any(on),
            Some(its) if its.on_parent => its.hidden.iter().any(on),
            // On the pasteboard it belongs to the page the row names.
            _ => i.page.as_ref().is_none_or(on),
        })
        .collect()
}

/// A kind of which a row limit leaves some out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Capped {
    pub kind: &'static str,
    pub total: usize,
    pub shown: usize,
}

/// `issues` with at most `limit` of each kind, the first ones as the panel orders them, and the
/// kinds that lost some.
pub fn limited(issues: Vec<Issue>, limit: usize) -> (Vec<Issue>, Vec<Capped>) {
    let mut left_out = HashSet::new();
    let mut capped = Vec::new();
    for k in info::grouped(&issues).into_iter().flat_map(|c| c.kinds) {
        let rest = k.rows.get(limit..).unwrap_or_default();
        if !rest.is_empty() {
            left_out.extend(rest.iter().copied());
            capped.push(Capped { kind: k.kind, total: k.rows.len(), shown: limit });
        }
    }
    let kept = issues.into_iter().enumerate().filter(|(i, _)| !left_out.contains(i)).map(|(_, issue)| issue).collect();
    (kept, capped)
}
