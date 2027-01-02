//! Queries for agents and UIs: document structure, items, pages.

use std::collections::HashSet;

use designcraft_doc::{Content, Document, Item, ItemId, Page, Spread, StoryId};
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

fn item_json(it: &Item) -> Value {
    let b = it.bounds();
    let mut v = json!({
        "id": it.id.0, "name": it.name, "kind": it.default_label(), "layer": it.layer.0,
        "bounds": [b.x0, b.y0, b.x1, b.y1], "fill": it.fill.swatch, "stroke": {"swatch": it.stroke.swatch, "weight": it.stroke.weight},
        "locked": it.locked, "hidden": it.hidden,
    });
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
        Content::Group { items } => v["children"] = Value::Array(items.iter().map(|c| item_json(c)).collect()),
        Content::Unassigned => {}
    }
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

/// Whether `it` belongs to page `pi` of spread `sp`.
/// On single-page spreads every item belongs to the sole page; on multi-page spreads an item
/// belongs to every page its horizontal bounds intersect (or, if wholly on the pasteboard, the
/// nearest page by horizontal centre).
fn item_on_page(sp: &Spread, pi: usize, it: &Item) -> bool {
    if sp.pages.len() <= 1 {
        return true;
    }
    let Some(p) = sp.pages.get(pi) else {
        return false;
    };
    let b = it.bounds();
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

/// Collect items whose id is in `wanted`, descending into groups so grouped children can be queried by id.
fn collect_matching_items<'a>(items: impl IntoIterator<Item = &'a std::sync::Arc<Item>>, wanted: &HashSet<ItemId>, out: &mut Vec<&'a Item>) {
    for it in items {
        if wanted.contains(&it.id) {
            out.push(it.as_ref());
        } else if let Content::Group { items: children } = &it.content {
            collect_matching_items(children, wanted, out);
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
    let Some(v) = p.get("ids") else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let arr = v.as_array().ok_or_else(|| bad("document.inspect", "`ids` must be an array of item ids"))?;
    let mut set = HashSet::with_capacity(arr.len());
    for el in arr {
        let id = el.as_u64().ok_or_else(|| bad("document.inspect", "`ids` entries must be non-negative integers"))?;
        set.insert(ItemId(id));
    }
    Ok(Some(set))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let d = &st.doc;
    let page_filter = parse_page_filter(p, d.page_count())?;
    let ids_filter = parse_ids_filter(p)?;
    let is_filtered = page_filter.is_some() || ids_filter.is_some();

    let mut matched_story_ids: HashSet<StoryId> = HashSet::new();
    let mut parent_matched_items: Vec<Value> = Vec::new();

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
        let final_items: Vec<&Item> = if let Some(wanted) = &ids_filter {
            let mut out = Vec::new();
            collect_matching_items(sp.items.iter(), wanted, &mut out);
            // A group can span facing pages even when its selected child does not.
            out.retain(|it| item_on_page(sp, target_pi, it));
            out
        } else {
            sp.items.iter().filter(|it| item_on_page(sp, target_pi, it)).map(|it| it.as_ref()).collect()
        };
        for it in &final_items {
            collect_story_ids(it, &mut matched_story_ids);
        }
        vec![json!({
            "index": target_si, "shuffle": sp.allow_shuffle, "hidden": sp.hidden,
            "pages": [page_json(d, target_si, target_pi, pg)],
            "items": final_items.into_iter().map(item_json).collect::<Vec<_>>(),
        })]
    } else if let Some(wanted) = &ids_filter {
        let mut out_spreads = Vec::new();
        for (si, sp) in d.spreads.iter().enumerate() {
            let mut matched = Vec::new();
            collect_matching_items(sp.items.iter(), wanted, &mut matched);
            if !matched.is_empty() {
                for it in &matched {
                    collect_story_ids(it, &mut matched_story_ids);
                }
                out_spreads.push(json!({
                    "index": si, "shuffle": sp.allow_shuffle, "hidden": sp.hidden,
                    "pages": sp.pages.iter().enumerate().map(|(pi, pg)| page_json(d, si, pi, pg)).collect::<Vec<_>>(),
                    "items": matched.into_iter().map(item_json).collect::<Vec<_>>(),
                }));
            }
        }
        for parent_sp in &d.parents {
            let mut matched = Vec::new();
            collect_matching_items(parent_sp.items.iter(), wanted, &mut matched);
            for it in matched {
                collect_story_ids(it, &mut matched_story_ids);
                parent_matched_items.push(item_json(it));
            }
        }
        out_spreads
    } else {
        Vec::new()
    };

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
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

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
