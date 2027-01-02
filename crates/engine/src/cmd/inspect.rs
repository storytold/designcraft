//! Queries for agents and UIs: document structure, items, pages.

use std::collections::HashSet;

use designcraft_doc::{Content, Document, Item, ItemId, Page, Spread, Story, StoryId};
use designcraft_geom::{Affine, Rect};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, has_doc};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "document.inspect",
            "Inspect Document",
            [],
            None,
            "{page? (0-based page index), ids? (array of item ids)} → pages, spreads, items, stories (with overset), styles, swatches, selection (omitted: whole document; with page or ids: only matching pages, items and their stories)",
            has_doc,
            inspect
        ),
        cmd!(query "app.links", "Community & Project Links", [], None,
            "{} → {discord, website, appPage, github, issues} (ArtCraft Discord, website, DesignCraft page and repository)", always, |_, _| Ok(crate::links::all())),
        cmd!(query "document.list", "List Documents", [], None, "{}", always, |s, _| {
            let preview = s.new_document_preview();
            Ok(json!(s
                .documents()
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let mut v = json!({"index": i, "title": d.title(), "dirty": d.is_dirty(), "active": Some(i) == s.active_index()});
                    // New Document's preview, not a document yet.
                    if preview == Some(d.uid) {
                        v["preview"] = json!(true);
                    }
                    v
                })
                .collect::<Vec<_>>()))
        }),
        cmd!(noundo "tool.select", "Select Tool", [], None, "{tool: selection|directSelection|type|rectangleFrame|…}", always, |s, p| {
            let t = p.get("tool").and_then(Value::as_str).unwrap_or("selection");
            if designcraft_tools::tool_info(t).is_none() && t != "placeGun" {
                return Err(bad("tool.select", format!("unknown tool `{t}`")));
            }
            s.set_tool(t);
            Ok(json!({"tool": s.tool_id()}))
        }),
        cmd!(query "tool.list", "List Tools", [], None, "{}", always, |_, _| Ok(serde_json::to_value(designcraft_tools::TOOL_GROUPS).unwrap_or_default())),
        cmd!(query "document.history", "History", [], None, "{}", has_doc, |s, _| {
            let st = s.doc()?;
            Ok(json!({"undo": st.history.undo.iter().map(|e| &e.label).collect::<Vec<_>>(), "redo": st.history.redo.iter().map(|e| &e.label).collect::<Vec<_>>()}))
        }),
    ]
}

fn item_json_fields(it: &Item, include_bounds: Option<Affine>) -> Value {
    let mut v = json!({
        "id": it.id.0, "name": it.name, "kind": it.default_label(), "layer": it.layer.0,
        "fill": it.fill.swatch, "stroke": {"swatch": it.stroke.swatch, "weight": it.stroke.weight},
        "locked": it.locked, "hidden": it.hidden,
    });
    if let Some(outer) = include_bounds {
        let b = it.bounds_under(outer).unwrap_or(Rect::ZERO);
        v["bounds"] = json!([b.x0, b.y0, b.x1, b.y1]);
    }
    match &it.content {
        Content::Text(t) => {
            v["story"] = json!(t.story.0);
            v["columns"] = json!(t.options.columns);
            v["columnRule"] = json!(t.options.column_rule);
            if t.options.column_rule {
                v["columnRuleWeight"] = json!(t.options.column_rule_weight);
                v["columnRuleColor"] = json!(t.options.column_rule_color);
                v["columnRuleTint"] = json!(t.options.column_rule_tint);
                v["columnRuleOffset"] = json!(t.options.column_rule_offset);
                v["columnRuleTopInset"] = json!(t.options.column_rule_top_inset);
                v["columnRuleBottomInset"] = json!(t.options.column_rule_bottom_inset);
            }
        }
        Content::Graphic(g) => v["asset"] = json!(g.asset.0),
        Content::Group { items } => {
            let child_outer = include_bounds.map(|_| Affine::IDENTITY);
            v["children"] = Value::Array(items.iter().map(|c| item_json_fields(c, child_outer)).collect());
        }
        Content::Unassigned => {}
    }
    v
}

fn item_json(it: &Item) -> Value {
    item_json_fields(it, Some(Affine::IDENTITY))
}

fn item_json_under(it: &Item, outer: Affine) -> Value {
    item_json_fields(it, Some(outer))
}

/// Anchored objects store anchor-local geometry rather than spread coordinates, so report their
/// owning `hostStory` and omit spread-space `bounds`.
fn anchored_item_json(it: &Item, host_story: StoryId) -> Value {
    let mut v = item_json_fields(it, None);
    v["hostStory"] = json!(host_story.0);
    v
}

fn page_json(d: &Document, si: usize, pi: usize, p: &Page) -> Value {
    let abs = d.first_page_of_spread(si) + pi;
    let (label, label_from) = d.page_color_label(p);
    json!({
        "index": abs, "name": d.page_name(abs), "bounds": [p.x, 0.0, p.x + p.width, p.height], "side": p.side,
        "parent": p.parent.and_then(|pid| d.parents.iter().find(|x| x.id == pid)).and_then(|x| x.parent.as_ref()).map(|i| i.label()),
        "margins": p.margins, "columns": p.columns.count, "gutter": p.columns.gutter,
        "colorLabel": label.map(|l| l.name()), "colorLabelFrom": label_from.name(),
        "customColumns": p.columns.valid_positions(p.margin_rect().width()).is_some(),
        "columnRects": p.column_rects().iter().map(|r| [r.x0, r.y0, r.x1, r.y1]).collect::<Vec<_>>(),
    })
}

fn collect_story_ids(it: &Item, out: &mut HashSet<StoryId>) {
    match &it.content {
        Content::Text(t) => {
            out.insert(t.story);
        }
        Content::Group { items } => {
            for child in items {
                collect_story_ids(child, out);
            }
        }
        Content::Graphic(_) | Content::Unassigned => {}
    }
}

/// Visit every top-level anchored item in `root` (including its footnotes, endnotes, and table cells).
fn visit_story_anchored_roots<'a>(root: &'a Story, mut f: impl FnMut(&'a Item)) {
    let mut stories = vec![root];
    while let Some(st) = stories.pop() {
        stories.extend(st.notes.iter().chain(&st.endnotes).map(|n| &n.text));
        stories.extend(st.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)));
        for obj in &st.objects {
            f(&obj.item);
        }
    }
}

fn story_has_anchored_items(root: &Story) -> bool {
    let mut found = false;
    visit_story_anchored_roots(root, |_| found = true);
    found
}

fn visit_frame_anchored_ids(ft: &designcraft_compose::FrameText, out: &mut HashSet<ItemId>) {
    for o in &ft.objects {
        out.insert(o.object.item.id);
    }
    for n in &ft.notes {
        for nft in &n.text.frames {
            visit_frame_anchored_ids(nft, out);
        }
    }
    for t in &ft.tables {
        for c in &t.cells {
            for cft in &c.text.frames {
                visit_frame_anchored_ids(cft, out);
            }
        }
    }
}

/// For a multi-frame threaded story that has at least one frame on `page_frames` and contains
/// anchored items, return the exact top-level anchored item IDs placed in `page_frames` (plus any
/// overset anchored items when the story's last frame sits on `page_frames`). Returns `None` when
/// no frame-level filtering is needed (single-frame stories, stories without anchored items, or
/// anchored-only stories).
fn threaded_story_anchored_roots_on_page(s: &Session, d: &Document, sid: StoryId, page_frames: &HashSet<ItemId>) -> Option<HashSet<ItemId>> {
    let story = d.story(sid)?;
    if story.frames.len() <= 1 || !story.frames.iter().any(|f| page_frames.contains(f)) || !story_has_anchored_items(story) {
        return None;
    }
    let cs = s.cache.get(d, sid, None);
    let includes_last = story.frames.last().is_some_and(|f| page_frames.contains(f));
    let mut on_page = HashSet::new();
    let mut other_placed = HashSet::new();
    for ft in &cs.frames {
        if page_frames.contains(&ft.frame) {
            visit_frame_anchored_ids(ft, &mut on_page);
        } else if includes_last {
            visit_frame_anchored_ids(ft, &mut other_placed);
        }
    }
    if includes_last {
        visit_story_anchored_roots(story, |it| {
            if !on_page.contains(&it.id) && !other_placed.contains(&it.id) {
                on_page.insert(it.id);
            }
        });
    }
    Some(on_page)
}

/// Expand `out` with the stories of any text frames anchored inside the already-matched stories
/// (including footnotes, endnotes, table cells, anchored groups, and nested anchored text frames).
/// When `page_frames` is given, threaded stories only expand anchored objects placed on those
/// frames, and any newly discovered anchored text frames are added to `page_frames` so mixed
/// anchored/spread threaded stories see their anchored frames too.
fn expand_anchored_stories(s: &Session, d: &Document, mut page_frames: Option<&mut HashSet<ItemId>>, out: &mut HashSet<StoryId>) {
    if !d.has_anchored_items() || out.is_empty() {
        return;
    }
    let mut queue: Vec<StoryId> = out.iter().copied().collect();
    while let Some(sid) = queue.pop() {
        let Some(root) = d.story(sid) else { continue };
        let allowed = page_frames.as_deref().and_then(|pf| threaded_story_anchored_roots_on_page(s, d, sid, pf));
        visit_story_anchored_roots(root, |it| {
            if allowed.as_ref().is_some_and(|set| !set.contains(&it.id)) {
                return;
            }
            let mut stack = vec![it];
            while let Some(cur) = stack.pop() {
                match &cur.content {
                    Content::Text(t) => {
                        let new_frame = page_frames.as_deref_mut().is_some_and(|pf| pf.insert(cur.id));
                        let new_story = out.insert(t.story);
                        if new_frame || new_story {
                            queue.push(t.story);
                        }
                    }
                    Content::Group { items } => stack.extend(items.iter().map(AsRef::as_ref)),
                    Content::Graphic(_) | Content::Unassigned => {}
                }
            }
        });
    }
}

/// Collect anchored items in `story` whose id is in `wanted`, descending into anchored groups.
/// When `allowed_roots` is `Some`, only top-level anchored roots in that set are inspected.
fn collect_matching_anchored_items<'a>(
    story: &'a Story,
    owner: StoryId,
    allowed_roots: Option<&HashSet<ItemId>>,
    wanted: &HashSet<ItemId>,
    out: &mut Vec<(StoryId, &'a Item)>,
) {
    visit_story_anchored_roots(story, |root_item| {
        if allowed_roots.is_some_and(|set| !set.contains(&root_item.id)) {
            return;
        }
        let mut stack = vec![root_item];
        while let Some(it) = stack.pop() {
            if wanted.contains(&it.id) {
                out.push((owner, it));
            } else if let Content::Group { items } = &it.content {
                stack.extend(items.iter().rev().map(AsRef::as_ref));
            }
        }
    });
}

/// Collect text frames (and their stories) that actually intersect page `pi` of spread `sp`,
/// descending through groups with accumulated ancestor transforms so a group spanning facing pages
/// only contributes host frames that sit on `pi`.
fn collect_page_text_frames<'a>(
    sp: &Spread,
    pi: usize,
    items: impl IntoIterator<Item = &'a std::sync::Arc<Item>>,
    parent_xf: Affine,
    frames: &mut HashSet<ItemId>,
    stories: &mut HashSet<StoryId>,
) {
    for it in items {
        match &it.content {
            Content::Text(t) => {
                if item_on_page(sp, pi, it, parent_xf) {
                    frames.insert(it.id);
                    stories.insert(t.story);
                }
            }
            Content::Group { items: children } => {
                collect_page_text_frames(sp, pi, children, parent_xf * it.xf, frames, stories);
            }
            Content::Graphic(_) | Content::Unassigned => {}
        }
    }
}

/// Whether `it` (with accumulated ancestor transform `parent_xf`) belongs to page `pi` of spread `sp`.
/// On single-page spreads every item belongs to the sole page; on multi-page spreads an item
/// belongs to every page its horizontal bounds intersect (or, if wholly on the pasteboard, the
/// nearest page by horizontal centre).
fn item_on_page(sp: &Spread, pi: usize, it: &Item, parent_xf: Affine) -> bool {
    if sp.pages.len() <= 1 {
        return true;
    }
    let Some(p) = sp.pages.get(pi) else {
        return false;
    };
    let b = it.bounds_under(parent_xf).unwrap_or(Rect::ZERO);
    let px0 = p.x;
    let px1 = p.x + p.width;
    let intersects = if (b.x1 - b.x0).abs() <= f64::EPSILON { b.x0 >= px0 && b.x0 <= px1 } else { b.x1 > px0 && b.x0 < px1 };
    if intersects {
        return true;
    }
    // Pasteboard item: assign to the closest page if it touches no page on the spread.
    let touches_any = sp.pages.iter().any(|pg| {
        let x0 = pg.x;
        let x1 = pg.x + pg.width;
        if (b.x1 - b.x0).abs() <= f64::EPSILON { b.x0 >= x0 && b.x0 <= x1 } else { b.x1 > x0 && b.x0 < x1 }
    });
    if !touches_any {
        let cx = 0.5 * (b.x0 + b.x1);
        return sp.page_at_x(cx) == Some(pi);
    }
    false
}

/// Collect items whose id is in `wanted`, descending into groups and carrying each match's
/// accumulated ancestor transform so grouped children keep their spread-space bounds.
fn collect_matching_items<'a>(
    items: impl IntoIterator<Item = &'a std::sync::Arc<Item>>,
    parent_xf: Affine,
    wanted: &HashSet<ItemId>,
    out: &mut Vec<(&'a Item, Affine)>,
) {
    for it in items {
        if wanted.contains(&it.id) {
            out.push((it.as_ref(), parent_xf));
        } else if let Content::Group { items: children } = &it.content {
            collect_matching_items(children, parent_xf * it.xf, wanted, out);
        }
    }
}

fn parse_page_filter(p: &Value, page_count: usize) -> Result<Option<usize>> {
    let Some(v) = p.get("page") else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let idx =
        v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("document.inspect", "`page` must be a non-negative integer (0-based)"))?;
    if idx >= page_count {
        return Err(bad("document.inspect", format!("page {idx} out of range (document has {page_count} pages, 0-based)")));
    }
    Ok(Some(idx))
}

fn parse_ids_filter(p: &Value) -> Result<Option<HashSet<ItemId>>> {
    let ids_v = p.get("ids").filter(|v| !v.is_null());
    let id_v = p.get("id").filter(|v| !v.is_null());
    if ids_v.is_some() && id_v.is_some() {
        return Err(bad("document.inspect", "pass either `ids` or `id`, not both"));
    }
    if let Some(v) = ids_v {
        let arr = v.as_array().ok_or_else(|| bad("document.inspect", "`ids` must be an array of item ids"))?;
        let mut set = HashSet::with_capacity(arr.len());
        for el in arr {
            let id = el.as_u64().ok_or_else(|| bad("document.inspect", "`ids` entries must be non-negative integers"))?;
            set.insert(ItemId(id));
        }
        return Ok(Some(set));
    }
    if let Some(v) = id_v {
        let id = v.as_u64().ok_or_else(|| bad("document.inspect", "`id` must be a non-negative integer"))?;
        let mut set = HashSet::with_capacity(1);
        set.insert(ItemId(id));
        return Ok(Some(set));
    }
    Ok(None)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let d = &st.doc;
    let page_filter = parse_page_filter(p, d.page_count())?;
    let ids_filter = parse_ids_filter(p)?;
    let is_filtered = page_filter.is_some() || ids_filter.is_some();

    let mut matched_story_ids: HashSet<StoryId> = HashSet::new();
    let mut parent_matched_items: Vec<Value> = Vec::new();
    let mut anchored_matched_items: Vec<Value> = Vec::new();
    let mut page_frames_opt: Option<HashSet<ItemId>> = None;

    let spreads: Vec<Value> = if !is_filtered {
        d.spreads
            .iter()
            .enumerate()
            .map(|(si, sp)| {
                json!({
                    "index": si, "shuffle": sp.allow_shuffle, "hidden": sp.hidden,
                    "pages": sp.pages.iter().enumerate().map(|(pi, pg)| page_json(d, si, pi, pg)).collect::<Vec<_>>(),
                    "items": sp.items.iter().map(|it| item_json(it)).collect::<Vec<_>>(),
                })
            })
            .collect()
    } else if let Some(abs_page) = page_filter {
        let Some((target_si, target_pi)) = d.page_loc(abs_page) else {
            return Err(bad("document.inspect", format!("page {abs_page} out of range (document has {} pages, 0-based)", d.page_count())));
        };
        let sp = &d.spreads[target_si];
        let pg = &sp.pages[target_pi];
        let mut page_frames = HashSet::new();
        let mut page_stories = HashSet::new();
        if d.has_anchored_items() {
            collect_page_text_frames(sp, target_pi, sp.items.iter(), Affine::IDENTITY, &mut page_frames, &mut page_stories);
            expand_anchored_stories(s, d, Some(&mut page_frames), &mut page_stories);
        }
        let final_items: Vec<(&Item, Affine)> = if let Some(wanted) = &ids_filter {
            let mut out = Vec::new();
            collect_matching_items(sp.items.iter(), Affine::IDENTITY, wanted, &mut out);
            // A group can span facing pages even when its selected child does not.
            out.retain(|(it, xf)| item_on_page(sp, target_pi, it, *xf));
            if d.has_anchored_items() {
                let mut owners: Vec<StoryId> = page_stories.into_iter().collect();
                owners.sort_by_key(|sid| sid.0);
                let mut matched_anchored = Vec::new();
                for owner in owners {
                    if let Some(story) = d.story(owner) {
                        let allowed = threaded_story_anchored_roots_on_page(s, d, owner, &page_frames);
                        collect_matching_anchored_items(story, owner, allowed.as_ref(), wanted, &mut matched_anchored);
                    }
                }
                for (owner, it) in matched_anchored {
                    collect_story_ids(it, &mut matched_story_ids);
                    anchored_matched_items.push(anchored_item_json(it, owner));
                }
            }
            out
        } else {
            sp.items.iter().filter(|it| item_on_page(sp, target_pi, it, Affine::IDENTITY)).map(|it| (it.as_ref(), Affine::IDENTITY)).collect()
        };
        for (it, _) in &final_items {
            collect_story_ids(it, &mut matched_story_ids);
        }
        if d.has_anchored_items() {
            page_frames_opt = Some(page_frames);
        }
        vec![json!({
            "index": target_si, "shuffle": sp.allow_shuffle, "hidden": sp.hidden,
            "pages": [page_json(d, target_si, target_pi, pg)],
            "items": final_items.into_iter().map(|(it, xf)| item_json_under(it, xf)).collect::<Vec<_>>(),
        })]
    } else if let Some(wanted) = &ids_filter {
        let mut out_spreads = Vec::new();
        for (si, sp) in d.spreads.iter().enumerate() {
            let mut matched = Vec::new();
            collect_matching_items(sp.items.iter(), Affine::IDENTITY, wanted, &mut matched);
            if !matched.is_empty() {
                for (it, _) in &matched {
                    collect_story_ids(it, &mut matched_story_ids);
                }
                out_spreads.push(json!({
                    "index": si, "shuffle": sp.allow_shuffle, "hidden": sp.hidden,
                    "pages": sp.pages.iter().enumerate().map(|(pi, pg)| page_json(d, si, pi, pg)).collect::<Vec<_>>(),
                    "items": matched.into_iter().map(|(it, xf)| item_json_under(it, xf)).collect::<Vec<_>>(),
                }));
            }
        }
        for parent_sp in &d.parents {
            let mut matched = Vec::new();
            collect_matching_items(parent_sp.items.iter(), Affine::IDENTITY, wanted, &mut matched);
            for (it, xf) in matched {
                collect_story_ids(it, &mut matched_story_ids);
                parent_matched_items.push(item_json_under(it, xf));
            }
        }
        if d.has_anchored_items() {
            let mut matched_anchored = Vec::new();
            for (&owner, story) in &d.stories {
                collect_matching_anchored_items(story, owner, None, wanted, &mut matched_anchored);
            }
            for (owner, it) in matched_anchored {
                collect_story_ids(it, &mut matched_story_ids);
                anchored_matched_items.push(anchored_item_json(it, owner));
            }
        }
        out_spreads
    } else {
        Vec::new()
    };

    if is_filtered {
        expand_anchored_stories(s, d, page_frames_opt.as_mut(), &mut matched_story_ids);
    }

    let stories: Vec<Value> = d
        .stories
        .values()
        .filter(|story| !is_filtered || matched_story_ids.contains(&story.id))
        .map(|story| {
            let cs = s.cache.get(d, story.id, None);
            let preview: String = story.text.chars().take(80).collect();
            json!({"id": story.id.0, "frames": story.frames.iter().map(|f| f.0).collect::<Vec<_>>(), "length": story.len(), "paragraphs": story.paras.len(),
                "overset": cs.overset_at.is_some(), "lines": cs.line_count(), "preview": preview})
        })
        .collect();
    let mut res = json!({
        "title": st.title(), "path": st.path, "dirty": st.is_dirty(), "pageCount": d.page_count(),
        "settings": {"pageWidth": d.settings.page_width, "pageHeight": d.settings.page_height, "facingPages": d.settings.facing_pages, "intent": d.settings.intent,
            "shufflePages": d.settings.shuffle_pages},
        "spreads": spreads,
        "parents": d.parents.iter().map(|p| {
            let based_on = p.parent.as_ref().and_then(|i| i.based_on).and_then(|b| d.parents.iter().find(|x| x.id == b)).and_then(|x| x.parent.as_ref()).map(|i| i.label());
            json!({"id": p.id.0, "label": p.parent.as_ref().map(|i| i.label()), "basedOn": based_on,
                "colorLabel": p.parent.as_ref().and_then(|i| i.color_label.as_ref()).map(|l| l.name()), "items": p.items.len()})
        }).collect::<Vec<_>>(),
        "layers": d.layers,
        "stories": stories,
        "paragraphStyles": d.styles.paragraph.iter().map(|p| &p.name).collect::<Vec<_>>(),
        "characterStyles": d.styles.character.iter().map(|p| &p.name).collect::<Vec<_>>(),
        "swatches": d.swatches.iter().map(|w| &w.name).collect::<Vec<_>>(),
        "selection": st.selection,
        "activeLayer": st.active_layer.0,
        "tool": s.tool_id(),
        "canUndo": !st.history.undo.is_empty(),
    });
    if !parent_matched_items.is_empty() {
        res["parentItems"] = Value::Array(parent_matched_items);
    }
    if !anchored_matched_items.is_empty() {
        res["anchoredItems"] = Value::Array(anchored_matched_items);
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::object::RemoveKeep;

    fn multi_page_session(facing: bool) -> (Session, u64, u64, u64) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 3, "facingPages": facing})).unwrap();
        let f0 =
            s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 200, 120], "content": "text", "text": "Page zero text"})).unwrap()["id"]
                .as_u64()
                .unwrap();
        let (sp1, x1, sp2, x2) = if facing { (1, 40.0, 1, 640.0) } else { (1, 40.0, 2, 40.0) };
        let f1 = s
            .execute("frame.create", &json!({"spread": sp1, "rect": [x1, 40, x1 + 160.0, 120], "content": "text", "text": "Page one text"}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let f2 = s
            .execute("frame.create", &json!({"spread": sp2, "rect": [x2, 40, x2 + 160.0, 120], "content": "text", "text": "Page two text"}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        (s, f0, f1, f2)
    }

    #[test]
    fn filter_by_page_returns_only_that_page_its_items_and_stories() {
        for facing in [false, true] {
            let (mut s, _f0, f1, f2) = multi_page_session(facing);
            let full = s.execute("document.inspect", &json!({})).unwrap();
            let p1 = s.execute("document.inspect", &json!({"page": 1})).unwrap();
            let p2 = s.execute("document.inspect", &json!({"page": 2})).unwrap();

            assert_eq!(p1["pageCount"], full["pageCount"]);
            assert_eq!(p1["spreads"].as_array().unwrap().len(), 1);
            assert_eq!(p1["spreads"][0]["pages"].as_array().unwrap().len(), 1);
            assert_eq!(p1["spreads"][0]["pages"][0]["index"], 1);
            let p1_ids: Vec<u64> = p1["spreads"][0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
            assert_eq!(p1_ids, vec![f1]);
            assert_eq!(p1["stories"].as_array().unwrap().len(), 1);
            assert!(p1["stories"][0]["preview"].as_str().unwrap().contains("Page one"));

            assert_eq!(p2["spreads"][0]["pages"][0]["index"], 2);
            let p2_ids: Vec<u64> = p2["spreads"][0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
            assert_eq!(p2_ids, vec![f2]);
            assert_eq!(p2["stories"].as_array().unwrap().len(), 1);
            assert!(p2["stories"][0]["preview"].as_str().unwrap().contains("Page two"));
        }
    }

    #[test]
    fn filter_by_ids_returns_only_matching_items_and_their_stories() {
        let (mut s, f0, _f1, f2) = multi_page_session(false);
        let filtered = s.execute("document.inspect", &json!({"ids": [f0, f2, 999999]})).unwrap();
        let spreads = filtered["spreads"].as_array().unwrap();
        assert_eq!(spreads.len(), 2);
        let returned_ids: Vec<u64> = spreads.iter().flat_map(|sp| sp["items"].as_array().unwrap()).map(|it| it["id"].as_u64().unwrap()).collect();
        assert_eq!(returned_ids, vec![f0, f2]);
        assert_eq!(filtered["stories"].as_array().unwrap().len(), 2);

        let empty = s.execute("document.inspect", &json!({"ids": []})).unwrap();
        assert!(empty["spreads"].as_array().unwrap().is_empty());
        assert!(empty["stories"].as_array().unwrap().is_empty());
    }

    #[test]
    fn filter_by_ids_finds_grouped_children_and_parent_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 1, "facingPages": false})).unwrap();
        let a = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 140, 100], "content": "text", "text": "Child A"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let b =
            s.execute("frame.create", &json!({"spread": 0, "rect": [160, 40, 260, 100], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.group", &json!({"ids": [a, b]})).unwrap();
        let parent_item = s
            .execute(
                "frame.create",
                &json!({"spread": {"kind": "parent", "index": 0}, "rect": [40, 10, 200, 30], "content": "text", "text": "Running head"}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();

        let res = s.execute("document.inspect", &json!({"ids": [a, parent_item]})).unwrap();
        let doc_ids: Vec<u64> = res["spreads"][0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
        assert_eq!(doc_ids, vec![a]);
        let parent_ids: Vec<u64> = res["parentItems"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
        assert_eq!(parent_ids, vec![parent_item]);
        assert_eq!(res["stories"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn combined_page_and_ids_intersects_both_filters() {
        let (mut s, f0, f1, _f2) = multi_page_session(false);
        let res = s.execute("document.inspect", &json!({"page": 1, "ids": [f0, f1]})).unwrap();
        let ids: Vec<u64> = res["spreads"][0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
        assert_eq!(ids, vec![f1]);
        assert_eq!(res["stories"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn combined_filter_checks_the_child_page_in_a_group_across_the_spine() {
        let (mut s, _, left, right) = multi_page_session(true);
        s.execute("object.group", &json!({"ids": [left, right]})).unwrap();

        let res = s.execute("document.inspect", &json!({"page": 1, "ids": [left, right]})).unwrap();
        let items = res["spreads"][0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], left);
        assert_eq!(res["stories"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn moved_rotated_and_nested_group_children_preserve_ancestor_transforms() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 3, "facingPages": true})).unwrap();
        // Spread 1 holds facing pages 1 (left, x in [0, 595.28]) and 2 (right, x in [595.28, 1190.55]).
        let a = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 140, 100], "content": "text", "text": "Nested A"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let b =
            s.execute("frame.create", &json!({"spread": 1, "rect": [160, 40, 260, 100], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let inner = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        let c =
            s.execute("frame.create", &json!({"spread": 1, "rect": [40, 140, 140, 200], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let outer = s.execute("object.group", &json!({"ids": [inner, c]})).unwrap()["id"].as_u64().unwrap();

        // Move the outer group 600 pt right (from left page 1 onto right page 2) and 20 pt down.
        s.execute("transform.move", &json!({"ids": [outer], "dx": 600, "dy": 20})).unwrap();

        let by_id = s.execute("document.inspect", &json!({"ids": [a]})).unwrap();
        let b_arr: Vec<f64> = by_id["spreads"][0]["items"][0]["bounds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        for (got, want) in b_arr.iter().zip([640.0, 60.0, 740.0, 120.0]) {
            assert!((got - want).abs() < 1e-6, "expected moved child bounds [640, 60, 740, 120], got {b_arr:?}");
        }

        // Combined page + ids must match page 2 (current location) and exclude page 1 (old location).
        let on_right = s.execute("document.inspect", &json!({"page": 2, "ids": [a]})).unwrap();
        assert_eq!(on_right["spreads"][0]["items"].as_array().unwrap().len(), 1);
        assert_eq!(on_right["spreads"][0]["items"][0]["id"], a);
        assert_eq!(on_right["stories"].as_array().unwrap().len(), 1);

        let on_left = s.execute("document.inspect", &json!({"page": 1, "ids": [a]})).unwrap();
        assert!(on_left["spreads"][0]["items"].as_array().unwrap().is_empty());
        assert!(on_left["stories"].as_array().unwrap().is_empty());

        // Rotate and scale the outer group; reported child bounds must still match spread-space bounds.
        s.execute("transform.rotate", &json!({"ids": [outer], "angle": 90})).unwrap();
        s.execute("transform.scale", &json!({"ids": [outer], "sx": 1.5, "sy": 0.5})).unwrap();
        let expected = {
            let d = &s.doc().unwrap().doc;
            let loc = d.find(ItemId(a)).unwrap();
            d.item_at(&loc).unwrap().bounds_under(d.parent_xf(&loc)).unwrap()
        };
        let transformed = s.execute("document.inspect", &json!({"ids": [a]})).unwrap();
        let got: Vec<f64> = transformed["spreads"][0]["items"][0]["bounds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        for (g, w) in got.iter().zip([expected.x0, expected.y0, expected.x1, expected.y1]) {
            assert!((g - w).abs() < 1e-6, "expected transformed bounds {expected:?}, got {got:?}");
        }
    }

    #[test]
    fn anchored_text_frames_and_nested_stories_appear_in_filtered_inspect() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 2, "facingPages": false})).unwrap();
        let f0 = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 240, 120], "content": "text", "text": "Host zero"})).unwrap();
        let f1 = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 240, 120], "content": "text", "text": "Host one"})).unwrap();
        let s0 = f0["story"].as_u64().unwrap();
        let s1 = f1["story"].as_u64().unwrap();

        let outer =
            s.execute("frame.create", &json!({"spread": 1, "rect": [40, 200, 140, 240], "content": "text", "text": "Outer anchored"})).unwrap();
        let outer_id = outer["id"].as_u64().unwrap();
        let outer_story = outer["story"].as_u64().unwrap();

        let inner = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 260, 120, 290], "content": "text", "text": "Inner nested"})).unwrap();
        let inner_id = inner["id"].as_u64().unwrap();
        let inner_story = inner["story"].as_u64().unwrap();

        s.execute("anchored.insert", &json!({"ids": [inner_id], "story": outer_story, "pos": 0})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [outer_id], "story": s1, "pos": 0})).unwrap();

        // Unfiltered inspect stays unchanged (no anchoredItems key).
        let full = s.execute("document.inspect", &json!({})).unwrap();
        assert!(full.get("anchoredItems").is_none());

        // Page 1 must include host story + outer anchored story + nested inner anchored story.
        let p1 = s.execute("document.inspect", &json!({"page": 1})).unwrap();
        let mut p1_stories: Vec<u64> = p1["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        p1_stories.sort();
        let mut expected_p1 = vec![s1, outer_story, inner_story];
        expected_p1.sort();
        assert_eq!(p1_stories, expected_p1);

        // Page 0 must include only f0's story.
        let p0 = s.execute("document.inspect", &json!({"page": 0})).unwrap();
        let p0_stories: Vec<u64> = p0["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        assert_eq!(p0_stories, vec![s0]);

        // ids query finds the anchored frame with its hostStory, omits misleading spread bounds,
        // and includes its own story plus nested anchored stories.
        let by_id = s.execute("document.inspect", &json!({"ids": [outer_id]})).unwrap();
        assert!(by_id["spreads"].as_array().unwrap().is_empty());
        let anchored = by_id["anchoredItems"].as_array().unwrap();
        assert_eq!(anchored.len(), 1);
        assert_eq!(anchored[0]["id"], outer_id);
        assert_eq!(anchored[0]["hostStory"], s1);
        assert!(anchored[0].get("bounds").is_none(), "anchored item must not report anchor-local geometry as spread bounds");
        let mut id_stories: Vec<u64> = by_id["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        id_stories.sort();
        let mut expected_id_stories = vec![outer_story, inner_story];
        expected_id_stories.sort();
        assert_eq!(id_stories, expected_id_stories);

        // Combined page + ids includes the anchored frame on its host's page and excludes it on page 0.
        let p1_by_id = s.execute("document.inspect", &json!({"page": 1, "ids": [outer_id]})).unwrap();
        assert_eq!(p1_by_id["anchoredItems"].as_array().unwrap().len(), 1);
        assert_eq!(p1_by_id["anchoredItems"][0]["id"], outer_id);

        let p0_by_id = s.execute("document.inspect", &json!({"page": 0, "ids": [outer_id]})).unwrap();
        assert!(p0_by_id.get("anchoredItems").is_none());
        assert!(p0_by_id["stories"].as_array().unwrap().is_empty());
    }

    #[test]
    fn anchored_objects_in_footnotes_and_table_cells_appear_in_filtered_inspect() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 2, "facingPages": false})).unwrap();
        s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 240, 120], "content": "text", "text": "Page zero"})).unwrap();
        let host = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 300, 300], "content": "text", "text": "Host text"})).unwrap();
        let host_story = host["story"].as_u64().unwrap();

        let fn_frame =
            s.execute("frame.create", &json!({"spread": 1, "rect": [40, 320, 120, 350], "content": "text", "text": "In footnote"})).unwrap();
        let fn_item_id = fn_frame["id"].as_u64().unwrap();
        let fn_story = fn_frame["story"].as_u64().unwrap();

        let cell_frame =
            s.execute("frame.create", &json!({"spread": 1, "rect": [140, 320, 220, 350], "content": "text", "text": "In cell"})).unwrap();
        let cell_item_id = cell_frame["id"].as_u64().unwrap();
        let cell_story = cell_frame["story"].as_u64().unwrap();

        // Place fn_frame inside a footnote and cell_frame inside a table cell of host_story.
        s.edit(|d, _| {
            let fn_item = d.remove_item_keep_story(ItemId(fn_item_id))?;
            let cell_item = d.remove_item_keep_story(ItemId(cell_item_id))?;
            let tid = d.alloc();
            let st = d.story_mut(StoryId(host_story)).unwrap();
            let note_id = st.insert_note(0, "Footnote body", designcraft_doc::ParaFormat::default()).unwrap();
            let note = st.notes.iter_mut().find(|n| n.id == note_id).unwrap();
            std::sync::Arc::make_mut(note).text.insert_object(0, designcraft_doc::AnchoredObject::new(fn_item, Default::default()));
            st.insert_table(st.len(), designcraft_doc::Table::new(tid, 1, 1, 0, 0, 100.0));
            let tbl = st.tables.get_mut(&tid).unwrap();
            std::sync::Arc::make_mut(tbl).cells[0].text.insert_object(0, designcraft_doc::AnchoredObject::new(cell_item, Default::default()));
            Ok(json!({}))
        })
        .unwrap();

        let p1 = s.execute("document.inspect", &json!({"page": 1})).unwrap();
        let mut p1_stories: Vec<u64> = p1["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        p1_stories.sort();
        let mut want = vec![host_story, fn_story, cell_story];
        want.sort();
        assert_eq!(p1_stories, want);

        let by_ids = s.execute("document.inspect", &json!({"ids": [fn_item_id, cell_item_id]})).unwrap();
        let mut found_ids: Vec<u64> = by_ids["anchoredItems"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
        found_ids.sort();
        let mut want_ids = vec![fn_item_id, cell_item_id];
        want_ids.sort();
        assert_eq!(found_ids, want_ids);
        assert!(by_ids["anchoredItems"].as_array().unwrap().iter().all(|i| i["hostStory"] == host_story && i.get("bounds").is_none()));
    }

    #[test]
    fn combined_filter_checks_each_grouped_host_frame_page_for_anchored_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 3, "facingPages": true})).unwrap();
        let left = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 200, 120], "content": "text", "text": "Left host"})).unwrap();
        let right = s.execute("frame.create", &json!({"spread": 1, "rect": [640, 40, 800, 120], "content": "text", "text": "Right host"})).unwrap();
        let left_id = left["id"].as_u64().unwrap();
        let right_id = right["id"].as_u64().unwrap();
        let left_story = left["story"].as_u64().unwrap();
        let right_story = right["story"].as_u64().unwrap();

        let right_note =
            s.execute("frame.create", &json!({"spread": 1, "rect": [640, 200, 740, 240], "content": "text", "text": "Right anchored"})).unwrap();
        let right_note_id = right_note["id"].as_u64().unwrap();
        let right_note_story = right_note["story"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [right_note_id], "story": right_story, "pos": 0})).unwrap();

        let left_note =
            s.execute("frame.create", &json!({"spread": 1, "rect": [40, 200, 140, 240], "content": "text", "text": "Left anchored"})).unwrap();
        let left_note_id = left_note["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [left_note_id], "story": left_story, "pos": 0})).unwrap();

        let grp = s.execute("object.group", &json!({"ids": [left_id, right_id]})).unwrap()["id"].as_u64().unwrap();

        // Left page (1) must exclude right_note even though the group spans both facing pages.
        let on_left = s.execute("document.inspect", &json!({"page": 1, "ids": [right_note_id]})).unwrap();
        assert!(on_left.get("anchoredItems").is_none());
        assert!(on_left["stories"].as_array().unwrap().is_empty());

        // Right page (2) must include right_note and its story.
        let on_right = s.execute("document.inspect", &json!({"page": 2, "ids": [right_note_id]})).unwrap();
        let anchored = on_right["anchoredItems"].as_array().unwrap();
        assert_eq!(anchored.len(), 1);
        assert_eq!(anchored[0]["id"], right_note_id);
        assert_eq!(anchored[0]["hostStory"], right_story);
        assert_eq!(on_right["stories"].as_array().unwrap().len(), 1);
        assert_eq!(on_right["stories"][0]["id"], right_note_story);

        // Moving the group +600 pt moves `left` onto page 2; its anchored item must follow page 2.
        s.execute("transform.move", &json!({"ids": [grp], "dx": 600, "dy": 0})).unwrap();
        let moved_left = s.execute("document.inspect", &json!({"page": 1, "ids": [left_note_id]})).unwrap();
        assert!(moved_left.get("anchoredItems").is_none());
        assert!(moved_left["stories"].as_array().unwrap().is_empty());

        let moved_right = s.execute("document.inspect", &json!({"page": 2, "ids": [left_note_id]})).unwrap();
        assert_eq!(moved_right["anchoredItems"].as_array().unwrap().len(), 1);
        assert_eq!(moved_right["anchoredItems"][0]["id"], left_note_id);
    }

    #[test]
    fn threaded_story_anchored_object_in_middle_frame_filters_to_middle_page_only() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 3, "facingPages": false})).unwrap();
        // Three threaded frames across pages 0, 1, 2: f0 and f1 are small so text flows through
        // page 0 -> page 1 -> page 2, with enough room in f2 that nothing is overset.
        let text = "alpha ".repeat(140);
        let f0 = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 140, 80], "content": "text", "text": text})).unwrap();
        let f1 = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 140, 120], "content": "text"})).unwrap();
        let f2 = s.execute("frame.create", &json!({"spread": 2, "rect": [40, 40, 440, 600], "content": "text"})).unwrap();
        let f0_id = f0["id"].as_u64().unwrap();
        let f1_id = f1["id"].as_u64().unwrap();
        let f2_id = f2["id"].as_u64().unwrap();
        let threaded_story = f0["story"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": f0_id, "to": f1_id})).unwrap();
        s.execute("text.thread", &json!({"from": f1_id, "to": f2_id})).unwrap();

        // Find a byte position inside the middle frame (f1) from composition before anchoring.
        let mid_pos = {
            let d = &s.doc().unwrap().doc;
            let cs = s.cache.get(d, StoryId(threaded_story), None);
            assert!(cs.overset_at.is_none(), "story must fit across the three frames without overset");
            let ft1 = cs.frame(ItemId(f1_id)).expect("middle frame must have composed text");
            let ft2 = cs.frame(ItemId(f2_id)).expect("last frame must have composed text");
            assert!(!ft1.lines.is_empty() && !ft2.lines.is_empty(), "text must flow through f1 into f2");
            ft1.range.start
        };

        let mid_note =
            s.execute("frame.create", &json!({"spread": 1, "rect": [200, 40, 260, 60], "content": "text", "text": "Middle note"})).unwrap();
        let mid_note_id = mid_note["id"].as_u64().unwrap();
        let mid_note_story = mid_note["story"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [mid_note_id], "story": threaded_story, "pos": mid_pos})).unwrap();

        // Independently verify via composition that mid_note is placed in f1 (NOT f0, NOT f2, NOT overset).
        {
            let d = &s.doc().unwrap().doc;
            let cs = s.cache.get(d, StoryId(threaded_story), None);
            assert!(cs.overset_at.is_none(), "story must still fit without overset after anchoring");
            assert!(cs.frame(ItemId(f0_id)).unwrap().objects.is_empty());
            assert!(cs.frame(ItemId(f1_id)).unwrap().objects.iter().any(|o| o.object.item.id == ItemId(mid_note_id)));
            assert!(cs.frame(ItemId(f2_id)).unwrap().objects.is_empty());
            assert!(!cs.frame(ItemId(f2_id)).unwrap().lines.is_empty(), "text must still continue onto page 2");
        }

        // Page 0 and page 2 must exclude mid_note_story; only page 1 includes it.
        for excluded_page in [0, 2] {
            let res = s.execute("document.inspect", &json!({"page": excluded_page})).unwrap();
            let stories: Vec<u64> = res["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
            assert_eq!(stories, vec![threaded_story], "page {excluded_page} must not include middle-page anchored story");

            let by_id = s.execute("document.inspect", &json!({"page": excluded_page, "ids": [mid_note_id]})).unwrap();
            assert!(by_id.get("anchoredItems").is_none(), "page {excluded_page} + ids must exclude middle-page anchored item");
            assert!(by_id["stories"].as_array().unwrap().is_empty());
        }

        let p1 = s.execute("document.inspect", &json!({"page": 1})).unwrap();
        let mut p1_stories: Vec<u64> = p1["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        p1_stories.sort();
        let mut want = vec![threaded_story, mid_note_story];
        want.sort();
        assert_eq!(p1_stories, want);

        let p1_by_id = s.execute("document.inspect", &json!({"page": 1, "ids": [mid_note_id]})).unwrap();
        assert_eq!(p1_by_id["anchoredItems"].as_array().unwrap().len(), 1);
        assert_eq!(p1_by_id["anchoredItems"][0]["id"], mid_note_id);
        assert_eq!(p1_by_id["anchoredItems"][0]["hostStory"], threaded_story);
        assert_eq!(p1_by_id["stories"].as_array().unwrap().len(), 1);
        assert_eq!(p1_by_id["stories"][0]["id"], mid_note_story);
    }

    #[test]
    fn threaded_story_overset_anchored_object_falls_back_to_last_frame_only() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 3, "facingPages": false})).unwrap();
        // Three small threaded frames so the end of the story overflows into overset.
        let text = "overflow ".repeat(200);
        let f0 = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 120, 60], "content": "text", "text": text})).unwrap();
        let f1 = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 120, 60], "content": "text"})).unwrap();
        let f2 = s.execute("frame.create", &json!({"spread": 2, "rect": [40, 40, 120, 60], "content": "text"})).unwrap();
        let f0_id = f0["id"].as_u64().unwrap();
        let f1_id = f1["id"].as_u64().unwrap();
        let f2_id = f2["id"].as_u64().unwrap();
        let threaded_story = f0["story"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": f0_id, "to": f1_id})).unwrap();
        s.execute("text.thread", &json!({"from": f1_id, "to": f2_id})).unwrap();

        let overset_note =
            s.execute("frame.create", &json!({"spread": 2, "rect": [200, 40, 260, 60], "content": "text", "text": "Overset note"})).unwrap();
        let overset_note_id = overset_note["id"].as_u64().unwrap();
        let overset_note_story = overset_note["story"].as_u64().unwrap();
        let end_pos = s.doc().unwrap().doc.story(StoryId(threaded_story)).unwrap().len();
        s.execute("anchored.insert", &json!({"ids": [overset_note_id], "story": threaded_story, "pos": end_pos})).unwrap();

        // Independently verify via composition that the story is overset and overset_note is unplaced.
        {
            let d = &s.doc().unwrap().doc;
            let cs = s.cache.get(d, StoryId(threaded_story), None);
            assert!(cs.overset_at.is_some(), "story must be overset");
            assert!(cs.frames.iter().all(|ft| ft.objects.iter().all(|o| o.object.item.id != ItemId(overset_note_id))));
        }

        // Pages 0 and 1 must not claim the overset anchored item; only the last frame's page (2) does.
        for excluded_page in [0, 1] {
            let res = s.execute("document.inspect", &json!({"page": excluded_page})).unwrap();
            let stories: Vec<u64> = res["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
            assert_eq!(stories, vec![threaded_story], "page {excluded_page} must not include overset anchored story");

            let by_id = s.execute("document.inspect", &json!({"page": excluded_page, "ids": [overset_note_id]})).unwrap();
            assert!(by_id.get("anchoredItems").is_none());
            assert!(by_id["stories"].as_array().unwrap().is_empty());
        }

        let p2 = s.execute("document.inspect", &json!({"page": 2})).unwrap();
        let mut p2_stories: Vec<u64> = p2["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        p2_stories.sort();
        let mut want = vec![threaded_story, overset_note_story];
        want.sort();
        assert_eq!(p2_stories, want);

        let p2_by_id = s.execute("document.inspect", &json!({"page": 2, "ids": [overset_note_id]})).unwrap();
        assert_eq!(p2_by_id["anchoredItems"].as_array().unwrap().len(), 1);
        assert_eq!(p2_by_id["anchoredItems"][0]["id"], overset_note_id);
        assert_eq!(p2_by_id["stories"].as_array().unwrap().len(), 1);
        assert_eq!(p2_by_id["stories"][0]["id"], overset_note_story);
    }

    #[test]
    fn single_item_id_alias_filters_and_validates() {
        let (mut s, f0, f1, _f2) = multi_page_session(false);

        // `check_params` accepts `id` for commands declaring `ids`; it must filter rather than return the whole document.
        let by_id = s.execute("document.inspect", &json!({"id": f1})).unwrap();
        let spreads = by_id["spreads"].as_array().unwrap();
        assert_eq!(spreads.len(), 1);
        let ids: Vec<u64> = spreads[0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect();
        assert_eq!(ids, vec![f1]);
        assert_eq!(by_id["stories"].as_array().unwrap().len(), 1);

        // Combined page + id intersects both filters.
        let wrong_page = s.execute("document.inspect", &json!({"page": 1, "id": f0})).unwrap();
        assert!(wrong_page["spreads"][0]["items"].as_array().unwrap().is_empty());
        assert!(wrong_page["stories"].as_array().unwrap().is_empty());

        // Invalid `id` or passing both `id` and `ids` must return an error.
        assert!(s.execute("document.inspect", &json!({"id": -1})).is_err());
        assert!(s.execute("document.inspect", &json!({"id": "7"})).is_err());
        assert!(s.execute("document.inspect", &json!({"id": f0, "ids": [f1]})).is_err());
    }

    #[test]
    fn threaded_story_with_anchored_and_spread_frames_includes_nested_anchored_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 2, "facingPages": false})).unwrap();
        let host = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 40, 300, 260], "content": "text", "text": "Host body"})).unwrap();
        let host_story = host["story"].as_u64().unwrap();
        let other = s.execute("frame.create", &json!({"spread": 1, "rect": [40, 40, 240, 120], "content": "text", "text": "Other page"})).unwrap();
        let other_story = other["story"].as_u64().unwrap();

        // Story S threads anchored frame A (inside host on page 0) into spread frame B (also on page 0).
        let a = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 300, 200, 380], "content": "text", "text": "Alpha Beta"})).unwrap();
        let a_id = a["id"].as_u64().unwrap();
        let mixed_story = a["story"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"spread": 0, "rect": [320, 40, 500, 200], "content": "unassigned"})).unwrap();
        let b_id = b["id"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": a_id, "to": b_id})).unwrap();

        // Anchor nested frame X inside A's text (start of mixed_story), then anchor A into host_story.
        let nested = s.execute("frame.create", &json!({"spread": 0, "rect": [40, 400, 100, 430], "content": "text", "text": "Nested X"})).unwrap();
        let nested_id = nested["id"].as_u64().unwrap();
        let nested_story = nested["story"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [nested_id], "story": mixed_story, "pos": 0})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [a_id], "story": host_story, "pos": 0})).unwrap();

        // Independently verify X is placed in anchored frame A (not spread frame B).
        {
            let d = &s.doc().unwrap().doc;
            let cs = s.cache.get(d, StoryId(mixed_story), None);
            assert!(cs.frame(ItemId(a_id)).unwrap().objects.iter().any(|o| o.object.item.id == ItemId(nested_id)));
            assert!(cs.frame(ItemId(b_id)).unwrap().objects.is_empty());
        }

        // Page 0 must include nested_story (and nested_id when queried with page + ids).
        let p0 = s.execute("document.inspect", &json!({"page": 0})).unwrap();
        let mut p0_stories: Vec<u64> = p0["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        p0_stories.sort();
        let mut want = vec![host_story, mixed_story, nested_story];
        want.sort();
        assert_eq!(p0_stories, want);

        let p0_by_id = s.execute("document.inspect", &json!({"page": 0, "ids": [nested_id]})).unwrap();
        assert_eq!(p0_by_id["anchoredItems"].as_array().unwrap().len(), 1);
        assert_eq!(p0_by_id["anchoredItems"][0]["id"], nested_id);
        assert_eq!(p0_by_id["anchoredItems"][0]["hostStory"], mixed_story);
        assert_eq!(p0_by_id["stories"].as_array().unwrap().len(), 1);
        assert_eq!(p0_by_id["stories"][0]["id"], nested_story);

        // Page 1 must exclude nested_id and nested_story.
        let p1 = s.execute("document.inspect", &json!({"page": 1})).unwrap();
        let p1_stories: Vec<u64> = p1["stories"].as_array().unwrap().iter().map(|st| st["id"].as_u64().unwrap()).collect();
        assert_eq!(p1_stories, vec![other_story]);

        let p1_by_id = s.execute("document.inspect", &json!({"page": 1, "ids": [nested_id]})).unwrap();
        assert!(p1_by_id.get("anchoredItems").is_none());
        assert!(p1_by_id["stories"].as_array().unwrap().is_empty());
    }

    #[test]
    fn invalid_filter_params_return_clear_errors() {
        let (mut s, _, _, _) = multi_page_session(false);
        assert!(s.execute("document.inspect", &json!({"page": 3})).is_err());
        assert!(s.execute("document.inspect", &json!({"page": -1})).is_err());
        assert!(s.execute("document.inspect", &json!({"page": "1"})).is_err());
        assert!(s.execute("document.inspect", &json!({"ids": "7"})).is_err());
        assert!(s.execute("document.inspect", &json!({"ids": [-5]})).is_err());
        assert!(s.execute("document.inspect", &json!({"unknown": 1})).is_err());
    }
}
