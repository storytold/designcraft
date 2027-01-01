//! Inserting, rotating, deleting, moving and duplicating pages, and applying parents to them.

use std::sync::Arc;

use super::super::adjust::{AdjustOptions, LayoutSnapshot, adjust_layout, adjusts_layout, with_report};
use super::super::parents::parent_ref;
use super::super::{CommandSpec, Result, Value, bad, cmd, has_doc, json, ok};
use super::{apply_parent_pages, distinct_pages, edit_spreads, page_indices};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.pages.insert",
            "Insert Pages…",
            ["Layout", "Pages"],
            Some("Cmd+Shift+P"),
            "{count?: 1 (1 to 9999), after?: 0-based page index (default: the last page; past it: at the end), before?: 0-based page index (instead of `after`), parent?: id|\"A-Parent\"|\"A\"|null (default: the parent of the page they follow, or of the first page), join?: bool (default true: next to a page named by `after` or `before` in a spread that doesn't shuffle, they go into that spread, up to 10 pages; false: after or before the whole spread, so `before` 0 is the start of the document)}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.insert";
                // A count that is given but is not a number of pages used to insert one page:
                // `0`, `-1` and `1.5` all came out as 1, and 10000 was quietly capped.
                let count = match p.get("count").filter(|v| !v.is_null()) {
                    None => 1,
                    Some(v) => match v.as_u64().filter(|n| (1..=9999).contains(n)).map(|n| n as usize) {
                        Some(n) => n,
                        None => return Err(bad(ID, format!("count {v}: 1 to 9999 pages"))),
                    },
                };
                let st = s.doc()?;
                let n = st.doc.page_count();
                // A placement given (null included) must be a page index; only when neither is
                // given do the pages go after the last.
                if p.get("after").is_some() && p.get("before").is_some() {
                    return Err(bad("layout.pages.insert", "give `after` or `before`, not both"));
                }
                // `before` names a page of the document; an `after` past the last page appends
                // (`insert_pages_bounds.rs` pins that).
                let index = |k: &str| match p.get(k) {
                    None => Ok(None),
                    Some(v) => v
                        .as_u64()
                        .map(|v| usize::try_from(v).unwrap_or(usize::MAX))
                        .filter(|&i| k == "after" || i < n)
                        .map(|i| Some(i.min(n.saturating_sub(1))))
                        .ok_or_else(|| bad(ID, format!("`{k}` must be the index of one of the {n} pages, not {v}"))),
                };
                // The page the new ones follow; none: they go first.
                let after = match (index("after")?, index("before")?) {
                    (_, Some(b)) => b.checked_sub(1),
                    (a, None) => Some(a.unwrap_or(n.saturating_sub(1))),
                };
                // The page whose spread they join when it doesn't shuffle, and whether they go before
                // it. Without a page named, at the end of the document, they get spreads of their own.
                let join = match p.get("join") {
                    None | Some(Value::Null) => true,
                    Some(v) => v.as_bool().ok_or_else(|| bad(ID, format!("`join` must be true or false, not {v}")))?,
                };
                let named = match (p.get("after").and_then(Value::as_u64), p.get("before").and_then(Value::as_u64)) {
                    (_, Some(b)) => usize::try_from(b).ok().map(|b| (b, true)),
                    (Some(a), None) => usize::try_from(a).ok().filter(|a| *a < n).map(|a| (a, false)),
                    _ => None,
                };
                let island = named.and_then(|(page, before)| {
                    let (si, pi) = st.doc.page_loc(page)?;
                    let sp = st.doc.spreads.get(si).filter(|sp| !sp.allow_shuffle)?;
                    let first = page.saturating_sub(pi);
                    // The page the new ones follow when they stay out of the spread.
                    let outside = if before { first.checked_sub(1) } else { first.checked_add(sp.pages.len())?.checked_sub(1) };
                    Some((page, before, outside))
                });
                // No parent given: the new pages continue the page they follow (the first page when
                // they go at the start), [None] included (#2788); in a document without pages, the
                // first parent.
                let parent = parent_ref(ID, &st.doc, p.get("parent"))?.unwrap_or_else(|| match st.doc.page(after.unwrap_or(0)) {
                    Some(pg) => pg.parent,
                    None => st.doc.parents.first().map(|x| x.id),
                });
                s.edit(|d, _| {
                    let ids = match island {
                        Some((page, before, _)) if join => {
                            d.insert_pages_in_spread(page, before, count, parent).map_err(|e| bad(ID, e.to_string()))?
                        }
                        Some((_, _, outside)) => d.insert_pages(outside, count, parent)?,
                        None => d.insert_pages(after, count, parent)?,
                    };
                    Ok(json!({"pages": ids.len(), "total": d.page_count()}))
                })
            }
        ),
        cmd!(
            "layout.rotateSpreadView",
            "Rotate Spread",
            [],
            None,
            "{spread?: index (0), angle: 90 (clockwise) | -90 | 180 | 0 (clear)} — turn one spread on screen (output is unaffected)",
            has_doc,
            |s, p| {
                let si = p.get("spread").and_then(Value::as_u64).unwrap_or(0) as usize;
                let angle = match p.get("angle") {
                    None => 90,
                    Some(v) => v.as_i64().ok_or_else(|| bad("layout.rotateSpreadView", "angle must be an integer multiple of 90 degrees"))?,
                };
                if angle % 90 != 0 {
                    return Err(bad("layout.rotateSpreadView", "angle must be an integer multiple of 90 degrees"));
                }
                s.edit(|d, _| {
                    let sp = d.spreads.get_mut(si).ok_or_else(|| bad("layout.rotateSpreadView", "no such spread"))?;
                    let pg = std::sync::Arc::make_mut(sp).pages.first_mut().ok_or_else(|| bad("layout.rotateSpreadView", "empty spread"))?;
                    pg.view_rotation = if angle == 0 { 0 } else { ((pg.view_rotation as i64 + angle.div_euclid(90)).rem_euclid(4)) as u8 };
                    Ok(json!({"rotation": pg.view_rotation as u32 * 90}))
                })
            }
        ),
        cmd!(
            "layout.pages.delete",
            "Delete Pages",
            ["Layout", "Pages"],
            None,
            "{pages: [0-based page indices]} → {deleted: how many pages were removed}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.delete";
                let pages = page_indices(ID, s.doc()?.doc.page_count(), p)?;
                let deleted = distinct_pages(&pages);
                s.edit(|d, sel| {
                    d.delete_pages(&pages).map_err(|e| bad(ID, e.to_string()))?;
                    sel.items.retain(|i| d.item(*i).is_some());
                    sel.text = sel.text.filter(|t| d.story(t.story).is_some());
                    Ok(json!({"deleted": deleted}))
                })
            }
        ),
        cmd!(
            "layout.pages.move",
            "Move Pages…",
            ["Layout", "Pages"],
            None,
            "{from, to} or {pages: [0-based page indices], before?: 0..=pageCount, after?: 0-based page index, to?: final start index} — a spread moved with all its pages stays together; a page that leaves a spread that doesn't shuffle becomes a spread of its own. A place inside such a spread is refused (`layout.pages.toSpread` adds pages there)",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.move";
                if p.get("pages").is_some() {
                    if p.get("from").is_some() {
                        return Err(bad(ID, "give `from` or `pages`, not both"));
                    }
                    let n = s.doc()?.doc.page_count();
                    let pages = page_indices(ID, n, p)?;
                    if pages.is_empty() {
                        return Err(bad(ID, "pages must not be empty"));
                    }
                    let (before, after, to) = (p.get("before"), p.get("after"), p.get("to"));
                    let given = [before.is_some(), after.is_some(), to.is_some()].into_iter().filter(|&x| x).count();
                    if given != 1 {
                        return Err(bad(ID, "give exactly one of `before`, `after`, or `to` with `pages`"));
                    }
                    let parse_bound = |key: &str, v: &Value, max: usize| {
                        v.as_u64()
                            .and_then(|u| usize::try_from(u).ok())
                            .filter(|&i| i <= max)
                            .ok_or_else(|| bad(ID, format!("`{key}` must be 0..={max}, not {v}")))
                    };
                    let insert_at = if let Some(v) = before {
                        parse_bound("before", v, n)?
                    } else if let Some(v) = after {
                        let i = parse_bound("after", v, n.saturating_sub(1))?;
                        i.saturating_add(1)
                    } else if let Some(v) = to {
                        let mut moving = pages.clone();
                        moving.sort_unstable();
                        moving.dedup();
                        let dest = parse_bound("to", v, n.saturating_sub(moving.len()))?;
                        (0..n).filter(|i| moving.binary_search(i).is_err()).nth(dest).unwrap_or(n)
                    } else {
                        return Err(bad(ID, "missing target"));
                    };
                    return edit_spreads(s, |d| {
                        d.move_pages(&pages, insert_at).map_err(|e| bad(ID, e.to_string()))?;
                        ok()
                    });
                }
                if p.get("before").is_some() || p.get("after").is_some() {
                    return Err(bad(ID, "`before` and `after` require `pages`"));
                }
                let from = p.get("from").and_then(Value::as_u64).ok_or_else(|| bad(ID, "missing from"))? as usize;
                let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(ID, "missing to"))? as usize;
                edit_spreads(s, |d| {
                    d.move_page(from, to).map_err(|e| bad(ID, e.to_string()))?;
                    ok()
                })
            }
        ),
        cmd!(
            "layout.pages.duplicateSpread",
            "Duplicate Spread",
            ["Layout", "Pages"],
            None,
            "{spread, atEnd?: bool (Duplicate Spread at End of Document; the Pages panel's New Page button takes a dropped page there), to?: page index the copied pages move to in the same undo step (the Pages panel's Alt-drag)} or {spreads: [0-based spread indices], atEnd?: bool (Duplicate Spreads at End of Document)} → {page: the copy's first page (0-based)} — the spread's pages (size, margins, columns, guides, liquid rule, color label, trap preset) and items; the copy of a hidden spread is hidden",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.duplicateSpread";
                let at_end = p.get("atEnd").and_then(Value::as_bool).unwrap_or(false);
                let to = p.get("to").and_then(Value::as_u64).map(|t| t as usize);
                let mut requested_spreads = Vec::new();
                let multi = if let Some(raw_list) = p.get("spreads") {
                    if p.get("spread").is_some() {
                        return Err(bad(ID, "give `spread` or `spreads`, not both"));
                    }
                    if p.get("to").is_some() {
                        return Err(bad(ID, "`to` is not supported with `spreads`"));
                    }
                    let arr = raw_list.as_array().ok_or_else(|| bad(ID, "spreads takes a list of spread indices"))?;
                    if arr.is_empty() {
                        return Err(bad(ID, "spreads must not be empty"));
                    }
                    let mut seen = std::collections::HashSet::new();
                    for v in arr {
                        let n = v.as_u64().ok_or_else(|| bad(ID, format!("spreads takes whole numbers, and {v} is not one")))?;
                        let si = usize::try_from(n).unwrap_or(usize::MAX);
                        if seen.insert(si) {
                            requested_spreads.push(si);
                        }
                    }
                    true
                } else {
                    requested_spreads.push(p.get("spread").and_then(Value::as_u64).unwrap_or(0) as usize);
                    false
                };
                let move_to = (!multi).then_some(to).flatten();
                s.edit(|d, _| duplicate_spreads(d, &requested_spreads, at_end, move_to))
            }
        ),
        cmd!(
            "layout.pages.applyParent",
            "Apply Parent to Pages…",
            ["Layout", "Pages"],
            None,
            "{pages: [0-based page indices] | 1-based range string (\"1-5, 8\", \"8-\", \"all\"), parent: id|\"A-Parent\"|\"A\"|null (null or \"[None]\" clears), adjustLayout?: bool (objects follow margins and columns that change with the parent; default false)} → {applied: how many pages took the parent, adjusted? (as for layout.adjust)}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.applyParent";
                let pages = apply_parent_pages(ID, s.doc()?.doc.page_count(), p)?;
                let applied = distinct_pages(&pages);
                let parent = parent_ref(ID, &s.doc()?.doc, p.get("parent"))?.unwrap_or(None);
                let adjusts = adjusts_layout(ID, p)?;
                s.edit(|d, _| {
                    let before = adjusts.then(|| LayoutSnapshot::take(d));
                    d.apply_parent(&pages, parent)?;
                    let adjusted = before.map(|b| adjust_layout(ID, d, &b, &AdjustOptions::default())).transpose()?;
                    Ok(with_report(json!({"applied": applied}), adjusted))
                })
            }
        ),
    ]
}

fn configure_copied_spread_pages(d: &mut designcraft_doc::Document, sp: &designcraft_doc::Spread, dst_ids: &[designcraft_doc::PageId]) {
    for (src, &dst_id) in sp.pages.iter().zip(dst_ids) {
        let Some((nsi, npi)) = d.spreads.iter().enumerate().find_map(|(si, nsp)| nsp.pages.iter().position(|pg| pg.id == dst_id).map(|pi| (si, pi)))
        else {
            continue;
        };
        let nsp = Arc::make_mut(&mut d.spreads[nsi]);
        let pg = &mut nsp.pages[npi];
        // A copy on the other side of the spine has its dragged columns mirrored.
        let columns = pg.columns_from(src);
        (pg.width, pg.height, pg.margins, pg.columns, pg.liquid) = (src.width, src.height, src.margins, columns, src.liquid);
        // Each copy keeps its page's own parent and page settings, as a copy to another document does.
        (pg.parent, pg.local_margins, pg.overridden) = (src.parent, src.local_margins, src.overridden.clone());
        (pg.show_parent_items, pg.show_parent_overlay) = (src.show_parent_items, src.show_parent_overlay);
        pg.color_label.clone_from(&src.color_label);
        pg.trap_preset.clone_from(&src.trap_preset);
        nsp.relayout();
    }
}

/// A spread's transition and rotation live on its first page: once every copy is in its final
/// place, a copy that starts a spread takes the source spread's and any other copy holds none,
/// even when repagination split the copies or a move gave them new neighbours.
fn give_copied_spreads_transition(d: &mut designcraft_doc::Document, copied: &[(&Arc<designcraft_doc::Spread>, Vec<designcraft_doc::PageId>)]) {
    for (sp, dst_ids) in copied {
        let Some(first) = sp.pages.first() else { continue };
        for &dst_id in dst_ids {
            let Some((nsi, npi)) =
                d.spreads.iter().enumerate().find_map(|(si, nsp)| nsp.pages.iter().position(|pg| pg.id == dst_id).map(|pi| (si, pi)))
            else {
                continue;
            };
            let pg = &mut Arc::make_mut(&mut d.spreads[nsi]).pages[npi];
            (pg.transition, pg.view_rotation) = if npi == 0 { (first.transition, first.view_rotation) } else { (None, 0) };
        }
    }
}

fn copy_copied_spread_guides(d: &mut designcraft_doc::Document, sp: &designcraft_doc::Spread, dst_ids: &[designcraft_doc::PageId]) {
    for (src, &dst_id) in sp.pages.iter().zip(dst_ids) {
        let Some((nsi, npi)) = d.spreads.iter().enumerate().find_map(|(si, nsp)| nsp.pages.iter().position(|pg| pg.id == dst_id).map(|pi| (si, pi)))
        else {
            continue;
        };
        let nsp = Arc::make_mut(&mut d.spreads[nsi]);
        let pg = &mut nsp.pages[npi];
        let dx = pg.x - src.x;
        pg.guides = src.guides.clone();
        for g in pg.guides.iter_mut().filter(|g| g.orientation == designcraft_doc::Orientation::Vertical) {
            g.position += dx;
        }
    }
}

/// The copy of a hidden spread is hidden, also when its pages land in a spread with others.
fn hide_copies_of_hidden_spreads(
    d: &mut designcraft_doc::Document,
    owners: &designcraft_doc::PageOwners,
    copied: &[(&Arc<designcraft_doc::Spread>, Vec<designcraft_doc::PageId>)],
) {
    let hidden: Vec<_> = copied.iter().filter(|(sp, _)| sp.hidden).flat_map(|(_, ids)| ids.iter().copied()).collect();
    d.hide_pages(owners, &d.page_positions(&hidden));
}

fn duplicate_spreads(d: &mut designcraft_doc::Document, requested_spreads: &[usize], at_end: bool, to: Option<usize>) -> Result<Value> {
    const ID: &str = "layout.pages.duplicateSpread";
    if to.is_some_and(|t| t > d.page_count()) {
        return Err(bad(ID, "no such page"));
    }
    let src_doc = d.clone();
    let mut owners = d.page_owners();
    let mut sources = Vec::with_capacity(requested_spreads.len());
    for &si in requested_spreads {
        let sp = src_doc.spreads.get(si).cloned().ok_or_else(|| bad(ID, "no such spread"))?;
        sources.push(sp);
    }
    // Pass 1: insert every copied page before configuring or placing items so later insertions do not repaginate
    // earlier copies out of their resolved placements.
    let mut first_copy_id: Option<designcraft_doc::PageId> = None;
    let mut copied = Vec::with_capacity(sources.len());
    for sp in &sources {
        let after = if at_end {
            d.page_count().saturating_sub(1)
        } else {
            sp.pages
                .last()
                .and_then(|last| d.pages().find(|(_, _, pg)| pg.id == last.id).map(|(abs, _, _)| abs))
                .unwrap_or_else(|| d.page_count().saturating_sub(1))
        };
        let parent = sp.pages.first().and_then(|pg| pg.parent);
        let dst_ids = d.insert_pages_owned(&owners, Some(after), sp.pages.len(), parent)?;
        if let Some(&id) = dst_ids.first() {
            first_copy_id.get_or_insert(id);
        }
        // Pages that don't shuffle are inserted one to a spread: the copy is one spread.
        d.group_copies(&owners, &[dst_ids.iter().copied().zip(sp.pages.iter().map(|pg| pg.side)).collect()]);
        copied.push((sp, dst_ids));
    }
    // Pass 2: settle every copied page's dimensions and spread layout first, then offset guides from final `pg.x`.
    for (sp, dst_ids) in &copied {
        configure_copied_spread_pages(d, sp, dst_ids);
    }
    for (sp, dst_ids) in &copied {
        copy_copied_spread_guides(d, sp, dst_ids);
    }
    // Pass 3: duplicate all copied items in a single batch so cross-spread threads and cross-references stay linked.
    let (mut placed, mut on) = (Vec::new(), Vec::new());
    for (sp, dst_ids) in &copied {
        let mut dst_pages = Vec::with_capacity(dst_ids.len());
        for &dst_id in dst_ids {
            let loc = d
                .spreads
                .iter()
                .enumerate()
                .find_map(|(nsi, nsp)| nsp.pages.iter().find(|pg| pg.id == dst_id).map(|pg| (nsi, pg.x, dst_id)))
                .ok_or_else(|| bad(ID, "insert failed"))?;
            dst_pages.push(loc);
        }
        for it in &sp.items {
            let pi = owners.page_on(sp, it).unwrap_or(0);
            let Some(src_pg) = sp.pages.get(pi) else { continue };
            let Some(&(nsi, dst_x, dst_id)) = dst_pages.get(pi) else { continue };
            let dx = dst_x - src_pg.x;
            placed.push((it.id, designcraft_doc::SpreadRef::Doc(nsi), designcraft_geom::Vec2::new(dx, 0.0)));
            on.push(dst_id);
        }
    }
    for (copy, page) in crate::cmd::object::duplicate_from_placed(d, &src_doc, &placed)?.into_iter().zip(on) {
        owners.record(copy, page);
    }
    if let (Some(to), Some((_, dst_ids))) = (to, copied.first()) {
        let copy = d.page_positions(dst_ids);
        // `to` counts pages without the copy.
        let gap = if copy.first().is_some_and(|first| to < *first) { to } else { to + copy.len() };
        d.move_pages_owned(&owners, &copy, gap)?;
        hide_copies_of_hidden_spreads(d, &owners, &copied);
        give_copied_spreads_transition(d, &copied);
        return Ok(json!({"page": to}));
    }
    hide_copies_of_hidden_spreads(d, &owners, &copied);
    give_copied_spreads_transition(d, &copied);
    let page = first_copy_id.and_then(|id| d.pages().find(|(_, _, pg)| pg.id == id).map(|(abs, _, _)| abs)).unwrap_or(0);
    Ok(json!({"page": page}))
}
