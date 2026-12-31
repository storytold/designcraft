//! Which pages share a spread, whether spreads shuffle, and which are hidden.

use designcraft_doc::Document;

use super::super::{CommandSpec, Result, Value, bad, cmd, has_doc, json};
use super::edit_spreads;

/// The indices `key` lists (whole numbers from `base`, below `base + count`), 0-based. `None`: not
/// given.
fn index_list(id: &str, p: &Value, key: &str, base: usize, count: usize, missing: &str) -> Result<Option<Vec<usize>>> {
    let raw = match p.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_array().ok_or_else(|| bad(id, format!("{key} takes a list of numbers")))?,
    };
    if raw.is_empty() {
        return Err(bad(id, format!("{key} must not be empty")));
    }
    let index = |v: &Value| {
        let i = v.as_u64().and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_sub(base));
        i.filter(|i| *i < count).ok_or_else(|| bad(id, missing))
    };
    raw.iter().map(index).collect::<Result<Vec<usize>>>().map(Some)
}

/// A whole number parameter; absent or null is `None`, anything else is refused.
fn whole(id: &str, p: &Value, key: &str) -> Result<Option<usize>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            v.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| bad(id, format!("{key} must be a whole number, not {v}")))
        }
    }
}

/// The spreads given by `spreads` (0-based) or as those of `pages` (1-based), each once.
fn spreads_param(id: &str, d: &Document, p: &Value) -> Result<Option<Vec<usize>>> {
    const MISSING: &str = "no such spread";
    let spreads = index_list(id, p, "spreads", 0, d.spreads.len(), MISSING)?;
    let pages = index_list(id, p, "pages", 1, d.page_count(), MISSING)?;
    let mut found = match (spreads, pages) {
        (Some(_), Some(_)) => return Err(bad(id, "give `spreads` or `pages`, not both")),
        (Some(spreads), None) => spreads,
        (None, Some(pages)) => pages.iter().filter_map(|page| d.page_loc(*page).map(|(si, _)| si)).collect(),
        (None, None) => return Ok(None),
    };
    found.sort_unstable();
    found.dedup();
    Ok(Some(found))
}

fn to_spread(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const ID: &str = "layout.pages.toSpread";
    let count = s.doc()?.doc.page_count();
    let spread = whole(ID, p, "spread")?.ok_or_else(|| bad(ID, "missing spread"))?;
    let at = whole(ID, p, "at")?;
    let list = index_list(ID, p, "pages", 1, count, "no such page")?;
    let page = whole(ID, p, "page")?;
    edit_spreads(s, |d| {
        match (list, page) {
            (Some(_), Some(_)) => return Err(bad(ID, "give `page` or `pages`, not both")),
            (Some(pages), None) => {
                if d.spreads.get(spread).is_some_and(|sp| sp.allow_shuffle) {
                    return Err(bad(ID, format!("spread {spread} shuffles: turn off Allow Selected Spread to Shuffle first")));
                }
                d.pages_to_spread(&pages, spread, at)
            }
            (None, Some(page)) => {
                let page = page.checked_sub(1).ok_or_else(|| bad(ID, "page is 1-based"))?;
                if at.is_some() { d.pages_to_spread(&[page], spread, at) } else { d.page_to_spread(page, spread) }
            }
            (None, None) => return Err(bad(ID, "missing page")),
        }
        .map_err(|e| bad(ID, e.to_string()))?;
        Ok(json!({"spreads": d.spreads.len()}))
    })
}

fn spread_shuffle(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const ID: &str = "layout.spreadShuffle";
    let spreads = match (spreads_param(ID, &s.doc()?.doc, p)?, whole(ID, p, "spread")?) {
        (Some(_), Some(_)) => return Err(bad(ID, "give `spread` or `spreads`/`pages`, not both")),
        (Some(spreads), None) => spreads,
        (None, si) => vec![si.unwrap_or(0)],
    };
    let allow = p.get("allow").and_then(Value::as_bool).unwrap_or(true);
    edit_spreads(s, |d| {
        d.set_spreads_shuffle(&spreads, allow).map_err(|_| bad(ID, "no such spread"))?;
        Ok(json!({"allow": allow, "spreads": spreads}))
    })
}

fn spread_visibility(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const ID: &str = "layout.spreadVisibility";
    let hidden = p.get("hidden").and_then(Value::as_bool).ok_or_else(|| bad(ID, "`hidden` must be true or false"))?;
    let spreads = spreads_param(ID, &s.doc()?.doc, p)?.ok_or_else(|| bad(ID, "give `spreads` or `pages`"))?;
    edit_spreads(s, |d| {
        let changed = d.set_spreads_hidden(&spreads, hidden).map_err(|e| bad(ID, e.to_string()))?;
        let off: Vec<usize> = d.spreads.iter().enumerate().filter(|(_, sp)| sp.hidden).map(|(si, _)| si).collect();
        Ok(json!({"changed": changed.len(), "visible": d.spreads.len().saturating_sub(off.len()), "hidden": off}))
    })
}

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.pages.toSpread",
            "Add Page to Spread",
            ["Layout", "Pages"],
            None,
            "{page?: 1-based, pages?: [1-based] (instead of `page`), spread: 0-based, at?: 0-based place in the spread (default: the end)} → {spreads} — the pages join that spread in document order (up to 10 pages). `pages` needs a spread that doesn't shuffle; with `page` the spread stops shuffling",
            has_doc,
            to_spread
        ),
        cmd!(
            "layout.pages.splitPage",
            "Split Page from Spread",
            [],
            None,
            "{page: 1-based} → {page: its new number (1-based), spreads} — a page of a spread that doesn't shuffle becomes a spread of its own right after it, with its side, objects and ruler guides; facing pages only. A page of a hidden spread is visible afterwards",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.splitPage";
                let page = whole(ID, p, "page")?.and_then(|n| n.checked_sub(1)).ok_or_else(|| bad(ID, "missing page (1-based)"))?;
                edit_spreads(s, |d| {
                    let at = d.split_page(page).map_err(|e| bad(ID, e.to_string()))?;
                    Ok(json!({"page": at.saturating_add(1), "spreads": d.spreads.len()}))
                })
            }
        ),
        cmd!(
            "layout.pages.splitSpread",
            "Split Spread into Single Pages",
            ["Layout", "Pages"],
            None,
            "{spread?: 0-based, page?: 1-based page (its spread, instead of `spread`)} → {spreads} — every page of the spread becomes a spread of its own, keeping its side, margins, objects and ruler guides; facing pages stay on, and the new spreads stop shuffling; those of a hidden spread stay hidden. PDF export of pages then has the bleed on all four sides",
            has_doc,
            |s, p| {
                // Absent or null is no selector; a value that isn't a whole number is refused, not ignored.
                let index = |key: &str| -> Result<Option<usize>> {
                    match p.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(v) => v
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .map(Some)
                            .ok_or_else(|| bad("layout.pages.splitSpread", format!("{key} must be a whole number in range"))),
                    }
                };
                let page = index("page")?;
                if page == Some(0) {
                    return Err(bad("layout.pages.splitSpread", "page is 1-based"));
                }
                let spread = index("spread")?;
                s.edit(|d, _| {
                    let si = match (page, spread) {
                        (Some(n), _) => d.page_loc(n - 1).ok_or_else(|| bad("layout.pages.splitSpread", "no such page"))?.0,
                        (None, Some(si)) => si,
                        (None, None) => return Err(bad("layout.pages.splitSpread", "missing spread or page")),
                    };
                    d.split_spread(si).map_err(|e| bad("layout.pages.splitSpread", e.to_string()))?;
                    Ok(json!({"spreads": d.spreads.len()}))
                })
            }
        ),
        cmd!(
            "layout.spreadShuffle",
            "Allow Selected Spread to Shuffle",
            ["Layout", "Pages"],
            None,
            "{spreads?: [0-based], pages?: [1-based] (their spreads, instead of `spreads`), spread?: 0-based (one spread; default 0), allow?: bool (default true)} → {allow, spreads} — off keeps each spread's pages together when pages are added, moved or removed; on regroups them with the pages around them",
            has_doc,
            spread_shuffle
        ),
        cmd!(
            "layout.documentShuffle",
            "Allow Document Pages to Shuffle",
            [],
            None,
            "{allow: bool} → {spreads, regrouped: how many spreads hold other pages than before} — off: every spread keeps its pages, and so do the spreads added later; on: all pages regroup",
            has_doc,
            |s, p| {
                const ID: &str = "layout.documentShuffle";
                let allow = p.get("allow").and_then(Value::as_bool).ok_or_else(|| bad(ID, "`allow` must be true or false"))?;
                edit_spreads(s, |d| {
                    let regrouped = d.set_document_shuffle(allow);
                    Ok(json!({"spreads": d.spreads.len(), "regrouped": regrouped}))
                })
            }
        ),
        cmd!(
            "layout.spreadVisibility",
            "Hide or Unhide Spread",
            [],
            None,
            "{spreads?: [0-based], pages?: [1-based] (their spreads, instead of `spreads`), hidden: bool} → {changed: how many spreads changed, visible: how many are shown, hidden: [0-based indices of the hidden spreads]} — a hidden spread stays in the document with its page numbers, but is left out of exports, print and Presentation; one spread always stays visible. Facing pages that shuffle can regroup, as hidden pages share spreads only with hidden ones",
            has_doc,
            spread_visibility
        ),
    ]
}
