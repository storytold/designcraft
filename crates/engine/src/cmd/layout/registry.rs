use std::sync::Arc;

use designcraft_doc::{Item, Story};

use super::layers::{duplicate_layer, set_layer};
use super::margins::{
    AdjustOptions, adjust_layout, adjust_layout_assigned, adjust_layout_repaginated, assign_items, column_guides_unlocked, margin_boxes,
    move_column_guide, scale_column_positions, scale_columns, set_margins_columns, shift_page_boxes_for_repagination,
};
use super::pages::{document_setup, page_options, page_size};
use super::parents::{new_parent, parent_options, parent_page_size, parent_page_target, parent_ref, parent_spread_index};
use super::sections::{ChapterEdit, SectionEdit, chapter_numbering, start_number};
use super::{CommandSpec, LAYER_COLORS, Layer, LayerId, Margins, Result, SpreadId, Value, bad, cmd, has_doc, json, ok, str_param};

fn numbering_edit(s: &crate::Session, p: &Value) -> Result<(SectionEdit, Option<ChapterEdit>)> {
    let section = SectionEdit::parse("layout.numberingOptions", s, p)?;
    let chapter = match p.get("chapter") {
        Some(c) => Some(ChapterEdit::parse("layout.numberingOptions", c)?),
        None => None,
    };
    Ok((section, chapter))
}

fn numbering_is_unchanged(d: &designcraft_doc::Document, section: &SectionEdit, chapter: Option<&ChapterEdit>) -> bool {
    section.planned_sections(&d.sections) == d.sections && chapter.is_none_or(|chapter| !chapter.changes(d))
}

fn numbering_result(d: &designcraft_doc::Document) -> Value {
    json!({"names": (0..d.page_count()).map(|i| d.page_name(i)).collect::<Vec<_>>(), "chapter": d.chapter_label()})
}

/// Pure, validated no-op probe. Errors and real changes MUST use the original execution path.
fn numbering_noop(s: &crate::Session, p: &Value) -> Option<Value> {
    let (section, chapter) = numbering_edit(s, p).ok()?;
    let d = &s.doc().ok()?.doc;
    numbering_is_unchanged(d, &section, chapter.as_ref()).then(|| numbering_result(d))
}

// A group can hold children on other layers, including in inactive states or pasted-into frames.
// Only references to removed layers change; surviving layers keep their assignments. Containers
// without such a reference stay shared with the undo history (copy-on-write only where one is).
fn item_uses_layers(it: &Item, gone: &[LayerId]) -> bool {
    let mut found = false;
    it.walk(&mut |i| found |= gone.contains(&i.layer));
    found
}

fn story_uses_layers(st: &Story, gone: &[LayerId]) -> bool {
    st.objects.iter().any(|o| item_uses_layers(&o.item, gone))
        || st.tables.values().any(|t| t.cells.iter().any(|c| story_uses_layers(&c.text, gone)))
        || st.notes.iter().chain(&st.endnotes).any(|n| story_uses_layers(&n.text, gone))
}

fn merge_item_layers(it: &mut Item, gone: &[LayerId], into: LayerId) {
    if gone.contains(&it.layer) {
        it.layer = into;
    }
    for child in it.children_mut().into_iter().flatten() {
        if item_uses_layers(child, gone) {
            merge_item_layers(Arc::make_mut(child), gone, into);
        }
    }
}

fn merge_story_layers(st: &mut Story, gone: &[LayerId], into: LayerId) {
    for object in &mut st.objects {
        if item_uses_layers(&object.item, gone) {
            merge_item_layers(&mut Arc::make_mut(object).item, gone, into);
        }
    }
    for table in st.tables.values_mut() {
        if table.cells.iter().any(|c| story_uses_layers(&c.text, gone)) {
            for cell in &mut Arc::make_mut(table).cells {
                merge_story_layers(&mut cell.text, gone, into);
            }
        }
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_uses_layers(&note.text, gone) {
            merge_story_layers(&mut Arc::make_mut(note).text, gone, into);
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.pages.insert",
            "Insert Pages…",
            ["Layout", "Pages"],
            Some("Cmd+Shift+P"),
            "{count?: 1 (1 to 9999), after?: 0-based page index (default: the last page; past it: at the end), before?: 0-based page index (instead of `after`; 0: at the start), parent?: id|\"A-Parent\"|\"A\"|null (default: the parent of the page they follow, or of the first page)}",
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
                // No parent given: the new pages continue the page they follow (the first page when
                // they go at the start), [None] included (#2788); in a document without pages, the
                // first parent.
                let parent = parent_ref(ID, &st.doc, p.get("parent"))?.unwrap_or_else(|| match st.doc.page(after.unwrap_or(0)) {
                    Some(pg) => pg.parent,
                    None => st.doc.parents.first().map(|x| x.id),
                });
                s.edit(|d, _| {
                    let ids = d.insert_pages(after, count, parent)?;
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
                    d.delete_pages(&pages)?;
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
            "{from, to} or {pages: [0-based page indices], before?: 0..=pageCount, after?: 0-based page index, to?: final start index}",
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
                    return s.edit(|d, _| {
                        d.move_pages(&pages, insert_at)?;
                        ok()
                    });
                }
                if p.get("before").is_some() || p.get("after").is_some() {
                    return Err(bad(ID, "`before` and `after` require `pages`"));
                }
                let from = p.get("from").and_then(Value::as_u64).ok_or_else(|| bad(ID, "missing from"))? as usize;
                let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(ID, "missing to"))? as usize;
                s.edit(|d, _| {
                    d.move_page(from, to)?;
                    ok()
                })
            }
        ),
        cmd!(
            "layout.pages.duplicateSpread",
            "Duplicate Spread",
            ["Layout", "Pages"],
            None,
            "{spread, atEnd?: bool (Duplicate Spread at End of Document; the Pages panel's New Page button takes a dropped page there), to?: page index the copied pages move to in the same undo step (the Pages panel's Alt-drag)} or {spreads: [0-based spread indices], atEnd?: bool (Duplicate Spreads at End of Document)} → {page: the copy's first page (0-based)} — the spread's pages (size, margins, columns, guides, liquid rule) and items",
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
            "{pages: [0-based page indices] | 1-based range string (\"1-5, 8\", \"8-\", \"all\"), parent: id|\"A-Parent\"|\"A\"|null (null or \"[None]\" clears)} → {applied: how many pages took the parent}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.pages.applyParent";
                let pages = apply_parent_pages(ID, s.doc()?.doc.page_count(), p)?;
                let applied = distinct_pages(&pages);
                let parent = parent_ref(ID, &s.doc()?.doc, p.get("parent"))?.unwrap_or(None);
                s.edit(|d, _| {
                    d.apply_parent(&pages, parent)?;
                    Ok(json!({"applied": applied}))
                })
            }
        ),
        cmd!(
            "layout.parents.new",
            "New Parent…",
            ["Layout", "Pages"],
            None,
            "{prefix?: 1–4 characters without `-` (default: the next free letter), name?: \"Parent\", basedOn?: id|\"A-Parent\"|\"A\"|null, pages?: 1–10, preset?: page size name, width?: points, height?: points, orientation?: portrait|landscape (applied after width/height: it puts the shorter side as width for portrait, as height for landscape, so it can swap them)} → {id, prefix}",
            has_doc,
            new_parent
        ),
        cmd!(
            "layout.parents.duplicate",
            "Duplicate Parent Spread",
            ["Layout", "Pages"],
            None,
            "{parent: id|\"A-Parent\"|\"A\"} — a copy with the next free prefix, its pages and items → {id, prefix}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.parents.duplicate";
                let Some(Some(id)) = parent_ref(ID, &s.doc()?.doc, p.get("parent"))? else {
                    return Err(bad(ID, "`parent` names the parent to duplicate"));
                };
                s.edit(|d, _| {
                    let prefix = d.next_parent_prefix();
                    let src = d.clone();
                    let ids: Vec<_> =
                        src.parent_index(id).and_then(|i| src.parents.get(i)).map(|sp| sp.items.iter().map(|i| i.id).collect()).unwrap_or_default();
                    let (new, at) = d.duplicate_parent_shell(id, &prefix)?;
                    crate::cmd::object::duplicate_from(d, &src, &ids, designcraft_doc::SpreadRef::Parent(at), designcraft_geom::Vec2::ZERO)?;
                    Ok(json!({"id": new.0, "prefix": prefix}))
                })
            }
        ),
        cmd!(
            "layout.parents.delete",
            "Delete Parent",
            [],
            None,
            "{id: parent spread id} — unapply the parent and keep local overrides as ordinary items",
            has_doc,
            |s, p| {
                let id = p.get("id").and_then(Value::as_u64).map(SpreadId).ok_or_else(|| bad("layout.parents.delete", "missing parent id"))?;
                s.edit(|d, sel| {
                    d.delete_parent(id)?;
                    *sel = Default::default();
                    ok()
                })?;
                let st = s.doc_mut()?;
                if st.doc.parents.is_empty() && st.editing_parents {
                    // Back on the document's pages: the local overrides kept as items there may
                    // reach past a page's stored pasteboard, as on any other view switch.
                    st.editing_parents = false;
                    st.refresh_pasteboards();
                }
                ok()
            }
        ),
        cmd!(
            noundo "layout.parents.edit",
            "Edit Parents",
            [],
            None,
            "{on?: bool, parent?: id|\"A-Parent\"|\"A\"} — show parent spreads on the canvas; `parent` shows that parent (and implies on). Turning on without `parent` shows the first parent",
            has_doc,
            |s, p| {
                const ID: &str = "layout.parents.edit";
                let doc = s.doc()?.doc.clone();
                let parent = match p.get("parent") {
                    None | Some(Value::Null) => None,
                    v => match parent_ref(ID, &doc, v)? {
                        Some(Some(id)) => Some(id),
                        _ => return Err(bad(ID, "`parent` names a parent to show")),
                    },
                };
                let st = s.doc_mut()?;
                let was = st.editing_parents;
                let on = p.get("on").and_then(Value::as_bool).unwrap_or(parent.is_some() || !was);
                st.editing_parents = on;
                st.selection = Default::default();
                st.refresh_pasteboards();
                st.bump_revision();
                // The parent to show: the one asked for, or the first when editing starts.
                let index = match parent {
                    Some(id) => doc.parent_index(id),
                    None if !was && !doc.parents.is_empty() => Some(0),
                    None => None,
                };
                let shown = index.filter(|_| on);
                if let Some(i) = shown {
                    s.ui_requests.push(crate::UiRequest::View { params: json!({"showSpread": designcraft_doc::SpreadRef::Parent(i)}) });
                }
                Ok(json!({"on": on, "parent": shown.and_then(|i| doc.parents.get(i)).map(|x| x.id.0)}))
            }
        ),
        cmd!(
            "layout.parents.options",
            "Parent Options…",
            [],
            None,
            "{parent: id|\"B-Parent\"|\"B\", prefix?: 1–4 characters without `-`, name?, basedOn?: id|\"A-Parent\"|\"A\"|null (= [None]), pages?: 1–10, preset?: page size name, width?: points, height?: points, orientation?: portrait|landscape (applied after width/height: it puts the shorter side as width for portrait, as height for landscape, so it can swap them)} — edit a parent spread's name, base, page count, size and orientation → {parent, prefix, name, basedOn}",
            has_doc,
            parent_options
        ),
        cmd!(
            "layout.marginsAndColumns",
            "Margins and Columns…",
            ["Layout"],
            None,
            "{pages?: [index] (default all), margins?: number|{top,bottom,inside,outside}, columns?, gutter?, adjustLayout?: bool (unlocked objects and ruler guides follow the margins; locked items, items on locked layers and locked guides keep their size and their place on the page), parent? (a parent's prefix, label or index)} — document pages take these as their own margins; with `parent` the parent's pages change instead (`pages` then indexes them), and so do the document pages without their own",
            has_doc,
            |s, p| {
                let pages: Option<Vec<usize>> =
                    p.get("pages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(|v| v as usize).collect());
                let parent = match p.get("parent") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(parent_spread_index(&s.doc()?.doc, v).ok_or_else(|| bad("layout.marginsAndColumns", "no such parent"))?),
                };
                let p = p.clone();
                let adjust = p.get("adjustLayout").and_then(Value::as_bool).unwrap_or(false);
                s.edit(|d, _| {
                    let before = adjust.then(|| margin_boxes(d));
                    if let Some(pi) = parent {
                        let n = d.parents.get(pi).map_or(0, |sp| sp.pages.len());
                        let sp = d.parents.get_mut(pi).map(std::sync::Arc::make_mut);
                        if let Some(sp) = sp {
                            for qi in pages.clone().unwrap_or_else(|| (0..n).collect()) {
                                if let Some(pg) = sp.pages.get_mut(qi) {
                                    set_margins_columns(pg, &p);
                                }
                            }
                        }
                        d.sync_parent_margins();
                    } else {
                        let all: Vec<usize> = pages.clone().unwrap_or_else(|| (0..d.page_count()).collect());
                        for abs in all {
                            let Some((si, pi)) = d.page_loc(abs) else { continue };
                            let Some(pg) = d.spreads.get_mut(si).map(std::sync::Arc::make_mut).and_then(|sp| sp.pages.get_mut(pi)) else { continue };
                            set_margins_columns(pg, &p);
                            pg.local_margins = true;
                        }
                    }
                    if let Some(b) = before {
                        adjust_layout(d, &b);
                    }
                    ok()
                })
            }
        ),
        cmd!(
            "layout.moveColumnGuide",
            "Move Column Guide",
            [],
            None,
            "{spread?, parent? (a parent's prefix, label or index: its spread instead of `spread`), page (index in the spread), gutter (0 = between the first two columns), position (the gutter's new left edge, spread x)} → {positions (each column's left and right edge from the margin box's left edge), left (where the gutter's left edge went, spread x)} — both guides of the gutter move, keeping its width, and stop at the neighbouring guides and the margins; a document page takes the result as its own columns, a parent page passes it to the pages that follow it; refused while column guides are locked",
            column_guides_unlocked,
            move_column_guide
        ),
        cmd!(
            "layout.documentSetup",
            "Document Setup…",
            ["File"],
            Some("Cmd+Alt+P"),
            "{width?, height?, pages?: count, startPage?: n, facingPages?, binding?: leftToRight|rightToLeft, intent?: print|web|mobile, margins?: n | {top, bottom, inside, outside} (every page and parent page), bleed?, slug?: n | [top, bottom, inside, outside], adjustLayout?: bool (unlocked objects and ruler guides follow the new page size and margins; locked items, items on locked layers and locked guides keep their size and their place on the page)} → the document setup (margins: the document's default margins)",
            has_doc,
            |s, p| {
                const ID: &str = "layout.documentSetup";
                let p = p.clone();
                if p.as_object().is_none_or(|o| o.is_empty()) {
                    return Ok(document_setup(&s.doc()?.doc));
                }
                let bleed = parse_edges_param(ID, &p, "bleed")?;
                let slug = parse_edges_param(ID, &p, "slug")?;
                let w = parse_page_dim(ID, &p, "width")?;
                let h = parse_page_dim(ID, &p, "height")?;
                let margins = parse_margins_param(ID, &p)?;
                let intent: Option<designcraft_doc::Intent> = p.get("intent").and_then(|v| serde_json::from_value(v.clone()).ok());
                let pages = p.get("pages").and_then(Value::as_u64).map(|n| n.clamp(1, 9999) as usize);
                let adjust = p.get("adjustLayout").and_then(Value::as_bool).unwrap_or(false);
                s.edit(|d, _| {
                    if let Some(m) = margins {
                        let new_w = w.unwrap_or(d.settings.page_width);
                        let new_h = h.unwrap_or(d.settings.page_height);
                        if !m.fits(new_w, new_h) {
                            return Err(bad(ID, "margins must fit within the page size"));
                        }
                    }
                    let before_state = adjust.then(|| {
                        let before = margin_boxes(d);
                        let assigned = assign_items(d, &before);
                        (before, assigned)
                    });
                    if let Some(f) = p.get("facingPages").and_then(Value::as_bool) {
                        d.settings.facing_pages = f;
                        if !f {
                            unlock_single_pages(d);
                        }
                    }
                    if let Some(b) = p.get("binding").and_then(Value::as_str) {
                        d.settings.right_to_left_binding = b == "rightToLeft";
                        d.order_parent_pages();
                    }
                    if let Some(b) = bleed {
                        d.settings.bleed = b;
                    }
                    if let Some(b) = slug {
                        d.settings.slug = b;
                    }
                    if let Some(i) = intent {
                        d.settings.intent = i;
                    }
                    if let Some(n) = p.get("startPage").map(|v| start_number(ID, "startPage", v)).transpose()? {
                        if !d.sections.iter().any(|x| x.start == 0) {
                            d.sections.insert(
                                0,
                                designcraft_doc::Section {
                                    start: 0,
                                    start_number: None,
                                    style: Default::default(),
                                    prefix: String::new(),
                                    marker: String::new(),
                                    include_prefix: false,
                                    layout: None,
                                },
                            );
                        }
                        if let Some(first) = d.sections.iter_mut().find(|x| x.start == 0) {
                            first.start_number = Some(n);
                        }
                    }
                    // Number of Pages: remove trailing pages now (before repagination/layout adjust);
                    // appending runs after size, margin and default reconciliation so new pages see
                    // the final dimensions and defaults.
                    if let Some(n) = pages {
                        let have = d.page_count();
                        if n < have {
                            d.delete_pages(&(n..have).collect::<Vec<_>>())?;
                        }
                    }
                    // A spread that lost pages to the new count may be single now.
                    if p.get("facingPages").and_then(Value::as_bool) == Some(false) {
                        unlock_single_pages(d);
                    }
                    // Adjust Layout repaginates first so it can move objects from their repaginated
                    // pages; otherwise the pages are resized first and repaginated last, which keeps
                    // each object at its distance from its page's left edge.
                    let item_before = before_state.as_ref().map(|(before, _)| {
                        d.repaginate();
                        shift_page_boxes_for_repagination(d, before)
                    });
                    // Pages with a liquid rule re-flow their objects (Adjust Layout aside).
                    // The guides count where they were with the objects, not where they moved with their page.
                    let liquid_before: Vec<(usize, usize, designcraft_geom::Rect, Vec<f64>)> = if adjust {
                        vec![]
                    } else {
                        d.spreads
                            .iter()
                            .enumerate()
                            .flat_map(|(si, sp)| {
                                sp.pages.iter().enumerate().filter(|(_, pg)| !pg.liquid.is_off()).map(move |(pi, pg)| {
                                    let guides = pg.guides.iter().filter(|g| g.liquid && g.orientation == designcraft_doc::Orientation::Vertical);
                                    (si, pi, pg.bounds(), guides.map(|g| g.position).collect())
                                })
                            })
                            .collect()
                    };
                    apply_document_setup_size_and_margins(d, w, h, margins);
                    if let (Some((guide_before, assigned)), Some(item_before)) = (before_state, item_before) {
                        adjust_layout_repaginated(d, &item_before, &guide_before, &assigned);
                    } else {
                        d.repaginate();
                    }
                    for (si, pi, old, guides) in liquid_before {
                        crate::cmd::liquid::apply_judging_guides_at(d, designcraft_doc::SpreadRef::Doc(si), pi, old, Some(guides));
                    }
                    if let Some(n) = pages {
                        let have = d.page_count();
                        if n > have {
                            let last = have.checked_sub(1);
                            let parent = last.and_then(|i| d.page_loc(i)).and_then(|(si, pi)| d.spreads[si].pages[pi].parent);
                            d.insert_pages(last, n - have, parent)?;
                        }
                    }
                    Ok(document_setup(d))
                })
            }
        ),
        cmd!(
            "layout.adjust",
            "Adjust Layout…",
            ["File"],
            Some("Alt+Shift+P"),
            "{width?: pt, height?: pt, autoAdjustMargins?: bool, margins?: n | {top, bottom, inside, outside}, bleed?: n | [top, bottom, inside, outside] (each edge 0–720 pt), adjustFontSize?: bool, fontSizeLimits?: bool (default: on when minFontSize or maxFontSize is sent), minFontSize?: pt (default 6 when limits are on), maxFontSize?: pt (default 324 when limits are on), adjustLockedContent?: bool} — the flags take true or false → the document setup",
            has_doc,
            |s, p| {
                const ID: &str = "layout.adjust";
                let p = p.clone();
                if p.as_object().is_none_or(|o| o.is_empty()) {
                    return Ok(document_setup(&s.doc()?.doc));
                }
                let w = parse_page_dim(ID, &p, "width")?;
                let h = parse_page_dim(ID, &p, "height")?;
                let bleed = parse_bleed_param(ID, &p)?;
                let margins = parse_margins_param(ID, &p)?;
                let auto_margins = parse_bool_param(ID, &p, "autoAdjustMargins")?.unwrap_or(false);
                let adjust_font_size = parse_bool_param(ID, &p, "adjustFontSize")?.unwrap_or(false);
                let adjust_locked_content = parse_bool_param(ID, &p, "adjustLockedContent")?.unwrap_or(false);
                let min_font = parse_font_limit(ID, &p, "minFontSize", 6.0)?;
                let max_font = parse_font_limit(ID, &p, "maxFontSize", 324.0)?;
                let font_limits =
                    parse_bool_param(ID, &p, "fontSizeLimits")?.unwrap_or_else(|| p.get("minFontSize").is_some() || p.get("maxFontSize").is_some());
                if font_limits && min_font > max_font {
                    let sent = |key: &str| p.get(key).is_some();
                    let msg = match (sent("minFontSize"), sent("maxFontSize")) {
                        (false, true) => format!("maxFontSize {max_font} is below the default minFontSize {min_font}; send minFontSize as well"),
                        (true, false) => format!("minFontSize {min_font} is above the default maxFontSize {max_font}; send maxFontSize as well"),
                        _ => "minFontSize must not exceed maxFontSize".to_string(),
                    };
                    return Err(bad(ID, msg));
                }
                s.edit(|d, _| {
                    let before = margin_boxes(d);
                    let assigned = assign_items(d, &before);
                    const PAGE_DIM_TOLERANCE: f64 = 1e-4;
                    let (old_w, old_h) = (d.settings.page_width, d.settings.page_height);
                    let new_w = w.unwrap_or(old_w);
                    let new_h = h.unwrap_or(old_h);
                    let width_changed = w.is_some() && (new_w - old_w).abs() > PAGE_DIM_TOLERANCE;
                    let height_changed = h.is_some() && (new_h - old_h).abs() > PAGE_DIM_TOLERANCE;
                    let size_changed = width_changed || height_changed;
                    let scale_margins = auto_margins && margins.is_none() && size_changed;
                    // Scale each page's margins by its own resize ratio and preserve valid
                    // asymmetric margins (overall fit is validated below).
                    let scaled_margins = |cur: Margins, old_pw: f64, old_ph: f64, pw: f64, ph: f64| {
                        let sx = if old_pw > 1e-6 { pw / old_pw } else { 1.0 };
                        let sy = if old_ph > 1e-6 { ph / old_ph } else { 1.0 };
                        Margins {
                            top: (cur.top * sy).max(0.0),
                            bottom: (cur.bottom * sy).max(0.0),
                            inside: (cur.inside * sx).max(0.0),
                            outside: (cur.outside * sx).max(0.0),
                        }
                    };
                    let margins_fit = |m: Margins, pw: f64, ph: f64, check_w: bool, check_h: bool| {
                        m.top.is_finite()
                            && m.bottom.is_finite()
                            && m.inside.is_finite()
                            && m.outside.is_finite()
                            && (!check_h || m.top + m.bottom < ph - 1e-6)
                            && (!check_w || m.inside + m.outside < pw - 1e-6)
                    };
                    // Validate every affected page's resulting margin box before mutating the document.
                    if size_changed || margins.is_some() {
                        let check_w = margins.is_some() || width_changed;
                        let check_h = margins.is_some() || height_changed;
                        if let Some(m) = margins
                            && !margins_fit(m, new_w, new_h, true, true)
                        {
                            return Err(bad(ID, "margins must fit within the page size"));
                        }
                        for pg in d.spreads.iter().chain(d.parents.iter()).flat_map(|sp| &sp.pages) {
                            let pw = if width_changed { new_w } else { pg.width };
                            let ph = if height_changed { new_h } else { pg.height };
                            let m = if let Some(m) = margins {
                                m
                            } else if scale_margins {
                                scaled_margins(pg.margins, pg.width, pg.height, pw, ph)
                            } else {
                                pg.margins
                            };
                            if !margins_fit(m, pw, ph, check_w, check_h) {
                                return Err(bad(ID, "margins must fit within the page size"));
                            }
                        }
                    }
                    let default_mw_before = {
                        let dm = d.default_margins();
                        (old_w - dm.inside - dm.outside).max(0.0)
                    };
                    if let Some(b) = bleed {
                        d.settings.bleed = b;
                    }
                    if width_changed {
                        d.settings.page_width = new_w;
                    }
                    if height_changed {
                        d.settings.page_height = new_h;
                    }
                    if let Some(m) = margins {
                        d.settings.margins = Some(m);
                    } else if size_changed {
                        reconcile_default_margins(d, old_w, old_h, width_changed, height_changed, scale_margins);
                    }
                    if size_changed || scale_margins || margins.is_some() {
                        let dm = d.default_margins();
                        let mw = (d.settings.page_width - dm.inside - dm.outside).max(0.0);
                        if let Some(c) = d.settings.columns.as_mut() {
                            scale_column_positions(c, default_mw_before, mw);
                        }
                        for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                            let sp = std::sync::Arc::make_mut(sp);
                            for pg in &mut sp.pages {
                                let pw = if width_changed { new_w } else { pg.width };
                                let ph = if height_changed { new_h } else { pg.height };
                                let width_before = pg.margin_rect().width();
                                if let Some(m) = margins {
                                    pg.margins = m;
                                } else if scale_margins {
                                    pg.margins = scaled_margins(pg.margins, pg.width, pg.height, pw, ph);
                                }
                                if width_changed {
                                    pg.width = new_w;
                                }
                                if height_changed {
                                    pg.height = new_h;
                                }
                                scale_columns(pg, width_before);
                            }
                            if size_changed {
                                sp.relayout();
                            }
                        }
                    }
                    if margins.is_some() {
                        d.unmark_matching_local_margins();
                    }
                    if size_changed || margins.is_some() {
                        d.mark_differing_margins_local();
                    }
                    adjust_layout_assigned(
                        d,
                        &before,
                        &assigned,
                        AdjustOptions { adjust_font_size, font_limits: font_limits.then_some((min_font, max_font)), adjust_locked_content },
                    );
                    Ok(document_setup(d))
                })
            }
        ),
        cmd!(
            "layout.pages.toSpread",
            "Add Page to Spread",
            ["Layout", "Pages"],
            None,
            "{page (1-based), spread (0-based)} — the page joins that spread (up to 10 pages; the spread stops shuffling)",
            has_doc,
            |s, p| {
                let page =
                    p.get("page").and_then(Value::as_u64).filter(|n| *n >= 1).ok_or_else(|| bad("layout.pages.toSpread", "missing page"))? as usize;
                let spread = p.get("spread").and_then(Value::as_u64).ok_or_else(|| bad("layout.pages.toSpread", "missing spread"))? as usize;
                s.edit(|d, _| {
                    d.page_to_spread(page - 1, spread)?;
                    Ok(json!({"spreads": d.spreads.len()}))
                })
            }
        ),
        cmd!(
            "layout.pages.splitSpread",
            "Split Spread into Single Pages",
            ["Layout", "Pages"],
            None,
            "{spread?: 0-based, page?: 1-based page (its spread, instead of `spread`)} → {spreads} — every page of the spread becomes a spread of its own, keeping its side, margins, objects and ruler guides; facing pages stay on, and the new spreads stop shuffling. PDF export of pages then has the bleed on all four sides",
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
            "{spread (0-based), allow: bool} — off keeps the spread's pages together when pages are added or removed",
            has_doc,
            |s, p| {
                let si = p.get("spread").and_then(Value::as_u64).unwrap_or(0) as usize;
                let allow = p.get("allow").and_then(Value::as_bool).unwrap_or(true);
                s.edit(|d, _| {
                    let sp = d.spreads.get_mut(si).ok_or_else(|| bad("layout.spreadShuffle", "no such spread"))?;
                    std::sync::Arc::make_mut(sp).allow_shuffle = allow;
                    if allow {
                        d.repaginate();
                    }
                    ok()
                })
            }
        ),
        cmd!(
            "layout.pageSize",
            "Page Size",
            [],
            None,
            "{pages: [1-based page numbers], width?, height?, preset?: \"A4\"|\"Letter\"|…, anchor?: 0–8 (reference point that stays put, row-major from the top-left; default 0)} — pages of their own size (Page tool); objects keep their place relative to the anchor, or follow the page's liquid rule",
            has_doc,
            page_size
        ),
        cmd!(
            "layout.parentPageSize",
            "Parent Page Size",
            [],
            None,
            "{parent: spread id, page: 0-based parent page index, width?, height?, anchor?: 0–8} — resize only this parent page, keeping document page sizes independent",
            has_doc,
            parent_page_size
        ),
        cmd!(
            noundo "layout.selectParentPage", "Select Parent Page", [], None,
            "{parent: spread id|null, page?: 0-based parent page index} — select a parent page with the Page tool; null clears the selection",
            has_doc, |s, p| {
                let target = match p.get("parent") {
                    Some(Value::Null) => None,
                    _ => Some(parent_page_target(&s.doc()?.doc, p, "layout.selectParentPage")?),
                };
                let st = s.doc_mut()?;
                st.selection = Default::default();
                st.selection.parent_page = target.map(|(si, pi)| (st.doc.parents[si].id, pi));
                st.bump_revision();
                ok()
            }
        ),
        cmd!(
            "layout.pageOptions",
            "Page Options",
            [],
            None,
            "{pages: [1-based], showParentOverlay?: bool} — Page tool options (Show Parent Page Overlay: the parent page's size drawn over the page)",
            has_doc,
            page_options
        ),
        cmd!(
            noundo "layout.selectPage",
            "Select Page",
            [],
            None,
            "{page: 1-based | null, ids?: [item ids] (objects selected with it: the Page tool on an object-based page)} — the page the Page tool selects (its handles, the Control panel)",
            has_doc,
            |s, p| {
            let n = s.doc()?.doc.page_count();
            let page = match p.get("page") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_u64().filter(|v| *v >= 1 && *v as usize <= n).ok_or_else(|| bad("layout.selectPage", format!("`page`: 1–{n}")))? as usize - 1),
            };
            let ids: Vec<designcraft_doc::ItemId> = {
                let d = &s.doc()?.doc;
                p.get("ids")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_u64).map(designcraft_doc::ItemId).filter(|id| d.item(*id).is_some()).collect())
                    .unwrap_or_default()
            };
            let st = s.doc_mut()?;
            if page.is_some() {
                st.selection = designcraft_doc::Selection::items(ids);
            }
            st.selection.page = page;
            st.selection.parent_page = None;
            st.bump_revision();
            Ok(json!({"page": page.map(|p| p + 1)}))
        }
        ),
        cmd!(
            "layout.section",
            "Numbering & Section Options…",
            ["Layout"],
            None,
            "{page (1-based; starts a section there), startNumber?: n (1–99999)|null (continue), style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|arabicLeadingZero|arabicThreeDigits|arabicFourDigits|kanji, prefix? (up to 8 characters; no + or comma), includePrefix?, marker?, remove?: bool}",
            has_doc,
            |s, p| {
                let edit = SectionEdit::parse("layout.section", s, p)?;
                s.edit(|d, _| {
                    edit.apply(d);
                    Ok(json!({"names": (0..d.page_count()).map(|i| d.page_name(i)).collect::<Vec<_>>()}))
                })
            }
        ),
        cmd!(
            "layout.chapterNumbering",
            "Document Chapter Numbering",
            [],
            None,
            "{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|arabicLeadingZero|arabicThreeDigits|arabicFourDigits, start?: n (Start Chapter Numbering at), source?: automatic|userDefined|sameAsPrevious} → {chapterNumber, label, style, source, book: the open book holding the document, or null}; no parameters reports the setting",
            has_doc,
            |s, p| {
                if p.as_object().is_none_or(|o| o.is_empty()) {
                    return chapter_numbering(s);
                }
                let edit = ChapterEdit::parse("layout.chapterNumbering", p)?;
                s.edit(|d, _| {
                    edit.apply(d);
                    ok()
                })?;
                chapter_numbering(s)
            }
        ),
        cmd!(
            on_document_change(numbering_noop) "layout.numberingOptions",
            "Apply Numbering & Section Options",
            [],
            None,
            "{page, …the settings as layout.section, chapter?: {…the settings as layout.chapterNumbering}} — the section and the document's chapter numbering in one undo step; if either is refused nothing changes",
            has_doc,
            |s, p| {
                // Re-parse after the original lifecycle prelude; never reuse a preflight plan.
                let (section, chapter) = numbering_edit(s, p)?;
                let current = &s.doc()?.doc;
                if numbering_is_unchanged(current, &section, chapter.as_ref()) {
                    return Ok(numbering_result(current));
                }
                s.edit(|d, _| {
                    section.apply(d);
                    if let Some(chapter) = &chapter {
                        chapter.apply(d);
                    }
                    Ok(numbering_result(d))
                })
            }
        ),
        cmd!("layer.move", "Move Layer", [], None, "{id, to: index (0 = top/frontmost)}", has_doc, |s, p| {
            let id = LayerId(p.get("id").and_then(Value::as_u64).ok_or_else(|| bad("layer.move", "missing id"))?);
            let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad("layer.move", "missing to"))?;
            s.edit(|d, _| {
                let i = d.layers.iter().position(|l| l.id == id).ok_or_else(|| bad("layer.move", "no such layer"))?;
                let to = usize::try_from(to).ok().filter(|t| *t < d.layers.len()).ok_or_else(|| bad("layer.move", "to out of range"))?;
                let l = d.layers.remove(i);
                d.layers.insert(to, l);
                ok()
            })
        }),
        cmd!(noundo "layer.selectItems", "Select All on Layer", [], None, "{id}", has_doc, |s, p| {
            let id = LayerId(p.get("id").and_then(Value::as_u64).unwrap_or(0));
            let st = s.doc_mut()?;
            let ids: Vec<_> = st.doc.spreads.iter().flat_map(|sp| sp.items.iter().filter(|i| i.layer == id && !i.locked).map(|i| i.id)).collect();
            st.selection = designcraft_doc::Selection::items(ids);
            st.bump_revision();
            ok()
        }),
        cmd!("layer.new", "New Layer…", [], None, "{name?}", has_doc, |s, p| {
            let name = str_param(p, "name").map(str::to_string);
            let r = s.edit(|d, _| {
                let id = LayerId(d.alloc());
                let n = d.layers.len();
                let name = name.clone().unwrap_or_else(|| format!("Layer {}", n + 1));
                d.layers.insert(
                    0,
                    Layer {
                        id,
                        name,
                        color: LAYER_COLORS[n % LAYER_COLORS.len()].1,
                        visible: true,
                        locked: false,
                        printable: true,
                        show_guides: true,
                        lock_guides: false,
                        suppress_wrap_when_hidden: false,
                    },
                );
                Ok(id)
            })?;
            s.doc_mut()?.active_layer = r;
            Ok(json!({"id": r.0}))
        }),
        cmd!(
            "layer.duplicate",
            "Duplicate Layer",
            [],
            None,
            "{id} → {id}. Adds a copy of the layer's settings and objects (document and parent spreads) above it, named \"<name> copy\"",
            has_doc,
            duplicate_layer
        ),
        cmd!(
            "layer.set",
            "Layer Options…",
            [],
            None,
            "{id, name?, color?: [r,g,b] | layer colour name (\"Light Blue\", \"Red\", …), visible?, locked?, printable?, showGuides?, lockGuides?, suppressWrapWhenHidden?} — names are unique and not empty",
            has_doc,
            set_layer
        ),
        cmd!(
            "layer.delete",
            "Delete Layer",
            [],
            None,
            "{id?: layer id, ids?: [layer ids]} — exactly one of them → {deleted}; their objects go too, and a document keeps at least one layer",
            has_doc,
            |s, p| {
                let ids = layer_ids_param(p)?;
                s.edit(|d, sel| {
                    if ids.iter().any(|id| d.layer(*id).is_none()) {
                        return Err(bad("layer.delete", "no such layer"));
                    }
                    if d.layers.len() <= ids.len() {
                        return Err(bad("layer.delete", "a document needs at least one layer"));
                    }
                    // Group members on a deleted layer go too; one inside a group that already went is gone with it.
                    let mut doomed = Vec::new();
                    for sp in d.spreads.iter().chain(d.parents.iter()) {
                        for it in &sp.items {
                            it.walk(&mut |i| {
                                if ids.contains(&i.layer) {
                                    doomed.push(i.id);
                                }
                            });
                        }
                    }
                    for i in doomed {
                        let _ = d.remove_item(i);
                    }
                    d.layers.retain(|l| !ids.contains(&l.id));
                    *sel = Default::default();
                    Ok(json!({"deleted": ids.len()}))
                })
            }
        ),
        cmd!(
            "layer.merge",
            "Merge Layers",
            [],
            None,
            "{ids: [layer ids], into?: layer id (default: the first)} — their objects move to `into`, the other layers are deleted",
            has_doc,
            |s, p| {
                let ids: Vec<LayerId> =
                    p.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(LayerId).collect()).unwrap_or_default();
                let into = p
                    .get("into")
                    .and_then(Value::as_u64)
                    .map(LayerId)
                    .or_else(|| ids.first().copied())
                    .ok_or_else(|| bad("layer.merge", "no layers"))?;
                let gone: Vec<LayerId> = ids.iter().copied().filter(|l| *l != into).collect();
                let r = s.edit(|d, _| {
                    if d.layer(into).is_none() || ids.iter().any(|l| d.layer(*l).is_none()) {
                        return Err(bad("layer.merge", "no such layer"));
                    }
                    for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                        if !sp.items.iter().any(|i| item_uses_layers(i, &gone)) {
                            continue;
                        }
                        for it in &mut Arc::make_mut(sp).items {
                            if item_uses_layers(it, &gone) {
                                merge_item_layers(Arc::make_mut(it), &gone, into);
                            }
                        }
                    }
                    for story in d.stories.values_mut() {
                        if story_uses_layers(story, &gone) {
                            merge_story_layers(Arc::make_mut(story), &gone, into);
                        }
                    }
                    d.layers.retain(|l| !gone.contains(&l.id));
                    Ok(json!({"merged": gone.len()}))
                })?;
                // Drawing continues on the layer that now holds the active layer's objects.
                let st = s.doc_mut()?;
                if gone.contains(&st.active_layer) {
                    st.active_layer = into;
                }
                Ok(r)
            }
        ),
        cmd!("layer.deleteUnused", "Delete Unused Layers", [], None, "{} — layers without objects (one layer always stays)", has_doc, |s, _| {
            s.edit(|d, _| {
                // Objects inside groups and objects anchored in text (cells and notes included) use their layers too.
                let in_use = |id: LayerId| {
                    let layer = [id];
                    d.spreads.iter().chain(d.parents.iter()).any(|sp| sp.items.iter().any(|i| item_uses_layers(i, &layer)))
                        || d.stories.values().any(|st| story_uses_layers(st, &layer))
                };
                let used: std::collections::HashSet<LayerId> = d.layers.iter().map(|l| l.id).filter(|id| in_use(*id)).collect();
                let before = d.layers.len();
                if used.is_empty() {
                    // No layer has objects: keep the first layer.
                    d.layers.truncate(1);
                } else {
                    d.layers.retain(|l| used.contains(&l.id));
                }
                Ok(json!({"deleted": before - d.layers.len()}))
            })
        }),
        cmd!(
            "layer.others",
            "Hide/Lock Others",
            [],
            None,
            "{id, hide?: bool, lock?: bool, show?: true (Show All Layers), unlock?: true (Unlock All Layers)} — Hide Others / Lock Others act on every layer but `id`",
            has_doc,
            |s, p| {
                let id = LayerId(p.get("id").and_then(Value::as_u64).unwrap_or(0));
                let f = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
                let (hide, lock, show, unlock) = (f("hide"), f("lock"), f("show"), f("unlock"));
                s.edit(|d, _| {
                    for l in &mut d.layers {
                        if show {
                            l.visible = true;
                        }
                        if unlock {
                            l.locked = false;
                        }
                        if l.id != id {
                            if hide {
                                l.visible = false;
                            }
                            if lock {
                                l.locked = true;
                            }
                        }
                    }
                    ok()
                })
            }
        ),
        cmd!(noundo "layer.activate", "Set Active Layer", [], None, "{id}", has_doc, |s, p| {
            let id = LayerId(p.get("id").and_then(Value::as_u64).unwrap_or(0));
            let st = s.doc_mut()?;
            if st.doc.layer(id).is_none() {
                return Err(bad("layer.activate", "no such layer"));
            }
            st.active_layer = id;
            st.bump_revision();
            ok()
        }),
    ]
}

/// The page indices a `layout.pages.*` command was given, in the order it passed them.
///
/// Both commands count pages from 0. An index past the last page used to be dropped in
/// silence, so a caller that was off by one deleted a different range and still read
/// `ok`; the sentence is the one the MCP export commands have used since #70.
fn page_indices(id: &str, count: usize, p: &Value) -> Result<Vec<usize>> {
    // A list that is missing, is not a list, or holds something that is not a whole number is
    // refused rather than filtered: dropping an entry silently is the same mistake this fixes,
    // one level up — the caller would be told a page was handled when it never was.
    let raw = p.get("pages").and_then(Value::as_array).ok_or_else(|| bad(id, "pages takes a list of page indices"))?;
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        let n = v.as_u64().ok_or_else(|| bad(id, format!("pages takes whole numbers, and {v} is not one")))?;
        let i = usize::try_from(n).unwrap_or(usize::MAX);
        if i >= count {
            return Err(bad(id, format!("no page {i} (the document has {count} pages, indices are 0-based)")));
        }
        out.push(i);
    }
    Ok(out)
}

/// The page indices `layout.pages.applyParent` was given: either a list of 0-based indices or a
/// 1-based range string (`"1-5, 8"`, `"8-"`, `"all"`). Empty or invalid strings are refused rather
/// than silently becoming all pages or a no-op.
pub(super) fn apply_parent_pages(id: &str, count: usize, p: &Value) -> Result<Vec<usize>> {
    match p.get("pages") {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err(bad(id, "empty page range (use \"all\" or a 1-based range like \"1-5, 8\")"));
            }
            if !trimmed.eq_ignore_ascii_case("all") && trimmed.split([',', ';']).any(|part| matches!(part.trim(), "" | "-")) {
                return Err(bad(id, format!("bad page range `{s}`")));
            }
            let pages = designcraft_doc::page_range::resolve_page_range(None, trimmed, count, designcraft_doc::page_range::PageNumbering::Absolute)
                .map_err(|e| bad(id, e.to_string()))?;
            if pages.is_empty() {
                return Err(bad(id, format!("bad page range `{s}`")));
            }
            Ok(pages)
        }
        Some(Value::Array(_)) => page_indices(id, count, p),
        _ => Err(bad(id, "pages takes a list of 0-based page indices or a 1-based page range string")),
    }
}

/// How many pages a list of indices names, counting a repeated index once.
pub(super) fn distinct_pages(pages: &[usize]) -> usize {
    let mut v = pages.to_vec();
    v.sort_unstable();
    v.dedup();
    v.len()
}

/// Parses a 4-edge parameter (`bleed` or `slug`) as a uniform number or `[top, bottom, inside, outside]`.
fn parse_edges_param(id: &str, p: &Value, key: &str) -> Result<Option<[f64; 4]>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 4 => {
            let v: Vec<f64> = a.iter().filter_map(Value::as_f64).filter(|v| v.is_finite()).map(|v| v.max(0.0)).collect();
            if v.len() == 4 { Ok(Some([v[0], v[1], v[2], v[3]])) } else { Err(bad(id, format!("{key}: expected four finite numbers"))) }
        }
        Some(v) => v
            .as_f64()
            .filter(|b| b.is_finite())
            .map(|b| Some([b.max(0.0); 4]))
            .ok_or_else(|| bad(id, format!("{key}: a number or [top, bottom, inside, outside]"))),
    }
}

/// Largest bleed edge `layout.adjust` accepts, in points (the Adjust Layout dialog's limit).
const MAX_ADJUST_BLEED: f64 = 720.0;

/// Parses the `bleed` parameter of `layout.adjust`: each edge must lie within `0..=720` pt rather
/// than being clamped.
fn parse_bleed_param(id: &str, p: &Value) -> Result<Option<[f64; 4]>> {
    let edges = parse_edges_param(id, p, "bleed")?;
    let in_range = |v: &Value| v.as_f64().is_some_and(|x| (0.0..=MAX_ADJUST_BLEED).contains(&x));
    let ok = match p.get("bleed") {
        Some(Value::Array(a)) => a.iter().all(in_range),
        Some(Value::Null) | None => true,
        Some(v) => in_range(v),
    };
    if ok { Ok(edges) } else { Err(bad(id, format!("bleed: each edge 0 to {MAX_ADJUST_BLEED} pt"))) }
}

/// Parses an optional boolean parameter, refusing any other JSON type.
fn parse_bool_param(id: &str, p: &Value, key: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(id, format!("{key}: true or false"))),
    }
}

/// Parses and validates a document `width` or `height` parameter in points.
fn parse_page_dim(id: &str, p: &Value, key: &str) -> Result<Option<f64>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    let x = v.as_f64().filter(|x| *x > 0.0 && *x <= 15552.0).ok_or_else(|| bad(id, format!("{key}: page size out of range (0 < size ≤ 216 in)")))?;
    Ok(Some(x))
}

/// Parses and validates a `margins` parameter (uniform number or `{top, bottom, inside, outside}`).
fn parse_margins_param(id: &str, p: &Value) -> Result<Option<Margins>> {
    let margins: Option<Margins> = match p.get("margins") {
        None => None,
        Some(Value::Number(n)) => n.as_f64().map(Margins::uniform),
        Some(v) => serde_json::from_value(v.clone()).ok(),
    };
    if margins.is_some_and(|m| ![m.top, m.bottom, m.inside, m.outside].iter().all(|v| v.is_finite() && (0.0..=15552.0).contains(v))) {
        return Err(bad(id, "margins: 0 to 216 in"));
    }
    if p.get("margins").is_some() && margins.is_none() {
        return Err(bad(id, "margins: a number or {top, bottom, inside, outside}"));
    }
    Ok(margins)
}

/// Scales or reconciles `d.settings.margins` after a document dimension change so document defaults
/// never exceed the resized document dimensions.
fn reconcile_default_margins(
    d: &mut designcraft_doc::Document,
    old_w: f64,
    old_h: f64,
    width_changed: bool,
    height_changed: bool,
    scale_margins: bool,
) {
    let (new_w, new_h) = (d.settings.page_width, d.settings.page_height);
    let current_dm = d.default_margins();
    let mut dm = if scale_margins {
        let sx = if width_changed && old_w > 1e-6 { new_w / old_w } else { 1.0 };
        let sy = if height_changed && old_h > 1e-6 { new_h / old_h } else { 1.0 };
        Margins {
            top: (current_dm.top * sy).max(0.0),
            bottom: (current_dm.bottom * sy).max(0.0),
            inside: (current_dm.inside * sx).max(0.0),
            outside: (current_dm.outside * sx).max(0.0),
        }
    } else {
        current_dm
    };
    if width_changed {
        Margins::fit_axis(&mut dm.inside, &mut dm.outside, old_w, new_w);
    }
    if height_changed {
        Margins::fit_axis(&mut dm.top, &mut dm.bottom, old_h, new_h);
    }
    if scale_margins || dm != current_dm {
        d.settings.margins = Some(dm);
    }
}

/// Applies `layout.documentSetup` page dimensions, margins, default reconciliation and column scaling.
fn apply_document_setup_size_and_margins(d: &mut designcraft_doc::Document, w: Option<f64>, h: Option<f64>, margins: Option<Margins>) {
    if w.is_none() && h.is_none() && margins.is_none() {
        return;
    }
    let (old_w, old_h) = (d.settings.page_width, d.settings.page_height);
    let default_mw_before = {
        let dm = d.default_margins();
        (old_w - dm.inside - dm.outside).max(0.0)
    };
    if let Some(w) = w {
        d.settings.page_width = w;
    }
    if let Some(h) = h {
        d.settings.page_height = h;
    }
    if let Some(m) = margins {
        d.settings.margins = Some(m);
    }
    for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
        let sp = std::sync::Arc::make_mut(sp);
        for pg in &mut sp.pages {
            let width_before = pg.margin_rect().width();
            if let Some(w) = w {
                pg.width = w;
            }
            if let Some(h) = h {
                pg.height = h;
            }
            if let Some(m) = margins {
                pg.margins = m;
            }
            if w.is_some() || margins.is_some() {
                scale_columns(pg, width_before);
            }
        }
        if w.is_some() || h.is_some() {
            sp.relayout();
        }
    }
    if margins.is_some() {
        // Pages that now match their parent page follow its later changes; local columns stay local.
        d.unmark_matching_local_margins();
        d.sync_parent_margins();
    } else if w.is_some() || h.is_some() {
        reconcile_default_margins(d, old_w, old_h, w.is_some(), h.is_some(), false);
    }
    if w.is_some() || margins.is_some() {
        let dm = d.default_margins();
        let mw = (d.settings.page_width - dm.inside - dm.outside).max(0.0);
        if let Some(c) = d.settings.columns.as_mut() {
            scale_column_positions(c, default_mw_before, mw);
        }
    }
}

/// Parses and validates a font-size limit parameter in points.
fn parse_font_limit(id: &str, p: &Value, key: &str, default: f64) -> Result<f64> {
    let Some(v) = p.get(key) else { return Ok(default) };
    v.as_f64()
        .filter(|x| x.is_finite() && (designcraft_doc::MIN_TYPE_SIZE..=designcraft_doc::MAX_TYPE_SIZE).contains(x))
        .ok_or_else(|| bad(id, format!("{key}: font size out of range ({}..={})", designcraft_doc::MIN_TYPE_SIZE, designcraft_doc::MAX_TYPE_SIZE)))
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

fn duplicate_spreads(d: &mut designcraft_doc::Document, requested_spreads: &[usize], at_end: bool, to: Option<usize>) -> Result<Value> {
    const ID: &str = "layout.pages.duplicateSpread";
    if to.is_some_and(|t| t > d.page_count()) {
        return Err(bad(ID, "no such page"));
    }
    let src_doc = d.clone();
    let mut sources = Vec::with_capacity(requested_spreads.len());
    for &si in requested_spreads {
        let sp = src_doc.spreads.get(si).cloned().ok_or_else(|| bad(ID, "no such spread"))?;
        sources.push(sp);
    }
    // Pass 1: insert every copied page before configuring or placing items so later insertions do not repaginate
    // earlier copies out of their resolved placements.
    let mut first_copy_id: Option<designcraft_doc::PageId> = None;
    let mut single_after = None;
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
        let dst_ids = d.insert_pages(Some(after), sp.pages.len(), parent)?;
        if let Some(&id) = dst_ids.first() {
            first_copy_id.get_or_insert(id);
        }
        single_after.get_or_insert(after);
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
    let mut placed = Vec::new();
    for (sp, dst_ids) in &copied {
        let mut dst_pages = Vec::with_capacity(dst_ids.len());
        for &dst_id in dst_ids {
            let loc = d
                .spreads
                .iter()
                .enumerate()
                .find_map(|(nsi, nsp)| nsp.pages.iter().find(|pg| pg.id == dst_id).map(|pg| (nsi, pg.x)))
                .ok_or_else(|| bad(ID, "insert failed"))?;
            dst_pages.push(loc);
        }
        for it in &sp.items {
            let pi = sp.page_at_x(it.bounds().center().x).unwrap_or(0);
            let Some(src_pg) = sp.pages.get(pi) else { continue };
            let Some(&(nsi, dst_x)) = dst_pages.get(pi) else { continue };
            let dx = dst_x - src_pg.x;
            placed.push((it.id, designcraft_doc::SpreadRef::Doc(nsi), designcraft_geom::Vec2::new(dx, 0.0)));
        }
    }
    crate::cmd::object::duplicate_from_placed(d, &src_doc, &placed)?;
    if let (Some(to), Some(sp), Some(after)) = (to, sources.first(), single_after) {
        let first = after + 1;
        // Moving a page shifts the ones between; order the moves so each copy keeps its place among the others.
        let n = sp.pages.len();
        if first < to {
            for k in (0..n).rev() {
                d.move_page(first + k, to + k)?;
            }
        } else {
            for k in 0..n {
                d.move_page(first + k, to + k)?;
            }
        }
        give_copied_spreads_transition(d, &copied);
        return Ok(json!({"page": to}));
    }
    give_copied_spreads_transition(d, &copied);
    let page = first_copy_id.and_then(|id| d.pages().find(|(_, _, pg)| pg.id == id).map(|(abs, _, _)| abs)).unwrap_or(0);
    Ok(json!({"page": page}))
}

/// Split pages only mean something with facing pages; without them every single-page spread shuffles again.
fn unlock_single_pages(d: &mut designcraft_doc::Document) {
    for sp in d.spreads.iter_mut().filter(|sp| !sp.allow_shuffle && sp.pages.len() == 1) {
        std::sync::Arc::make_mut(sp).allow_shuffle = true;
    }
}

/// `layer.delete`'s targets: `id` or `ids`, exactly one of them, each a layer id (duplicates count once).
fn layer_ids_param(p: &Value) -> Result<Vec<LayerId>> {
    let give = || bad("layer.delete", "give id or ids");
    let entries: Vec<&Value> = match (p.get("id"), p.get("ids")) {
        (Some(id), None) => vec![id],
        (None, Some(ids)) => ids.as_array().filter(|a| !a.is_empty()).ok_or_else(give)?.iter().collect(),
        _ => return Err(give()),
    };
    let mut ids: Vec<LayerId> = Vec::with_capacity(entries.len());
    for entry in entries {
        let id = entry.as_u64().map(LayerId).ok_or_else(|| bad("layer.delete", "no such layer"))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod page_index_tests {
    use serde_json::json;

    fn four_pages() -> crate::Session {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s
    }

    fn pages_left(s: &crate::Session) -> usize {
        s.doc().unwrap().doc.page_count()
    }

    /// An index past the last page is an error that names it, and nothing is removed.
    #[test]
    fn a_page_index_past_the_end_is_refused_and_nothing_is_deleted() {
        let mut s = four_pages();
        let err = s.execute("layout.pages.delete", &json!({"pages": [4]})).unwrap_err().to_string();
        assert!(err.contains("no page 4"), "the message names the index: {err}");
        assert!(err.contains("indices are 0-based"), "and the base: {err}");
        assert_eq!(pages_left(&s), 4, "nothing went");
    }

    /// The reply says how many pages went, and a page named twice is one page.
    #[test]
    fn deleting_says_how_many_pages_went() {
        let mut s = four_pages();
        let r = s.execute("layout.pages.delete", &json!({"pages": [0, 1]})).unwrap();
        assert_eq!(r["deleted"], 2);
        assert_eq!(pages_left(&s), 2);
        // A page named twice is one page, not two.
        let mut s = four_pages();
        let r = s.execute("layout.pages.delete", &json!({"pages": [1, 1]})).unwrap();
        assert_eq!(r["deleted"], 1);
        assert_eq!(pages_left(&s), 3);
    }

    /// Three pages named of four leave one, which is allowed even with a repeat.
    #[test]
    fn a_page_named_twice_does_not_count_as_two_against_the_last_one_left() {
        // Four pages, three named (one of them twice): that leaves one and is allowed.
        let mut s = four_pages();
        let r = s.execute("layout.pages.delete", &json!({"pages": [0, 0, 1, 2]})).unwrap();
        assert_eq!(r["deleted"], 3);
        assert_eq!(pages_left(&s), 1);
    }

    /// Applying a parent reports how many pages took it, and the pages really do.
    #[test]
    fn applying_a_parent_says_how_many_pages_took_it() {
        let mut s = four_pages();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let r = s.execute("layout.pages.applyParent", &json!({"pages": [1, 2], "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 2);
        let doc = s.doc().unwrap();
        for page in [1usize, 2] {
            assert!(doc.doc.page(page).unwrap().parent.is_some(), "page {page} took the parent");
        }
    }

    /// Refused before the edit starts, so no page changes parent.
    #[test]
    fn a_page_index_past_the_end_is_refused_by_a_parent() {
        let mut s = four_pages();
        // Pages are born on the default parent A, so what must not change is which parent they have.
        let b = s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap();
        let before: Vec<_> = (0..4).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent.map(|p| p.0)).collect();
        let err = s.execute("layout.pages.applyParent", &json!({"pages": [4], "parent": "B"})).unwrap_err().to_string();
        assert!(err.contains("no page 4"), "{err}");
        let after: Vec<_> = (0..4).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent.map(|p| p.0)).collect();
        assert_eq!(before, after, "no page changed parent");
        assert!(!after.contains(&Some(b)), "and none took B");
    }

    /// A malformed list is refused instead of quietly dropping the entries it cannot read.
    #[test]
    fn a_malformed_page_list_is_refused_instead_of_ignored() {
        let mut s = four_pages();
        for list in [json!({"pages": "4"}), json!({"pages": [1, "2"]}), json!({})] {
            let err = s.execute("layout.pages.delete", &list).unwrap_err().to_string();
            assert!(err.contains("pages takes"), "refused: {list} → {err}");
        }
        assert_eq!(pages_left(&s), 4, "and nothing went");
    }

    /// Both commands' `params` doc states that the indices count from 0.
    #[test]
    fn both_commands_state_the_base_in_their_params() {
        for id in ["layout.pages.delete", "layout.pages.applyParent"] {
            let spec = crate::cmd::command_specs().iter().find(|s| s.id == id).unwrap();
            assert!(spec.params.contains("0-based"), "{id} says its base: {}", spec.params);
        }
    }

    /// `layout.pages.applyParent` accepts 1-based range strings and `"all"` and undoes in one step.
    #[test]
    fn apply_parent_accepts_one_based_page_ranges_and_all() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
        let a = s.doc().unwrap().doc.parents[0].id;
        let b = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let parents = |s: &crate::Session| (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent).collect::<Vec<_>>();

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "1-3, 5", "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 4);
        assert_eq!(parents(&s), [Some(b), Some(b), Some(b), Some(a), Some(b), Some(a)]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(parents(&s), [Some(a); 6], "single-step undo restores all pages");

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "5-", "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 2);
        assert_eq!(parents(&s), [Some(a), Some(a), Some(a), Some(a), Some(b), Some(b)]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "-2", "parent": "[None]"})).unwrap();
        assert_eq!(r["applied"], 2);
        assert_eq!(parents(&s), [None, None, Some(a), Some(a), Some(b), Some(b)]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "2-4, 3-5", "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 4);
        assert_eq!(parents(&s), [None, Some(b), Some(b), Some(b), Some(b), Some(b)]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "ALL", "parent": null})).unwrap();
        assert_eq!(r["applied"], 6);
        assert_eq!(parents(&s), [None; 6]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "all", "parent": "A"})).unwrap();
        assert_eq!(r["applied"], 6);
        assert_eq!(parents(&s), [Some(a); 6]);
    }

    /// Invalid, empty, and out-of-range page ranges are refused atomically with no document or undo change.
    #[test]
    fn apply_parent_refuses_invalid_and_out_of_range_page_ranges_without_mutating() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let before: Vec<_> = (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent).collect();
        let undo_before = s.doc().unwrap().history.undo.len();

        for bad_pages in [
            json!(""),
            json!("   "),
            json!(","),
            json!("1,"),
            json!(",2"),
            json!("1,,3"),
            json!("-"),
            json!("1, -"),
            json!("1;-"),
            json!("0"),
            json!("0-2"),
            json!("4-2"),
            json!("1-2-3"),
            json!("abc"),
            json!("7"),
            json!("2-7"),
            json!("7-"),
            json!(4),
            json!(null),
        ] {
            let err = s.execute("layout.pages.applyParent", &json!({"pages": bad_pages, "parent": "B"})).unwrap_err().to_string();
            assert!(!err.is_empty(), "refused: {bad_pages}");
        }
        assert!(s.execute("layout.pages.applyParent", &json!({"parent": "B"})).is_err());

        let after: Vec<_> = (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent).collect();
        assert_eq!(before, after, "no page changed parent");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before, "no undo step recorded");
    }
}
