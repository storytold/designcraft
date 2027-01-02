//! Parent item overrides (Layout › Pages): copy parent-page items onto a document page so they
//! can be edited there (the parent's version is hidden on that page), remove those local
//! overrides, or detach them from the parent.

use std::collections::{HashMap, HashSet};

use designcraft_doc::{Document, Item, ItemId, SpreadRef, StoryId};
use designcraft_geom::Vec2;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

/// The parent item override commands: override, remove local overrides, detach.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.overrideParentItems",
            "Override All Parent Page Items",
            ["Layout", "Pages"],
            Some("Cmd+Alt+Shift+L"),
            "{page (0-based), ids?: parent items (default: all that show on the page)} → {ids} the page's editable copies",
            has_doc,
            override_items
        ),
        cmd!(
            "layout.removeOverrides",
            "Remove All Local Overrides",
            ["Layout", "Pages"],
            None,
            "{page (0-based)} — deletes the page's overridden copies; the parent items show again",
            has_doc,
            remove_overrides
        ),
        cmd!(
            "layout.detachAll",
            "Detach All Objects from Parent",
            ["Layout", "Pages"],
            None,
            "{page (0-based)} — the page's overridden copies become ordinary items",
            has_doc,
            detach_all
        ),
    ]
}

fn page_param(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let d = &s.doc()?.doc;
    let page = p.get("page").and_then(Value::as_u64).map(|v| v as usize).or_else(|| {
        let st = s.active()?;
        st.selection.items.first().and_then(|i| st.doc.page_of_item(*i))
    });
    let page = page.unwrap_or(0);
    if page >= d.page_count() {
        return Err(bad(cmd, format!("no page {page}")));
    }
    Ok(page)
}

/// The parent items that show on a document page (its parent's and that parent's bases', back to
/// front, less those already overridden), each with the offset from its parent spread to the
/// document spread. `None` when the page has no parent.
fn parent_items(d: &Document, page: usize) -> Option<Vec<(ItemId, Vec2)>> {
    let (si, pi) = d.page_loc(page)?;
    let sr = SpreadRef::Doc(si);
    if d.shown_parent_pages(sr, pi).is_empty() {
        return None;
    }
    Some(d.shown_parent_items(sr, pi).into_iter().map(|s| (s.item.id, Vec2::new(s.dx, 0.0))).collect())
}

/// `layout.overrideParentItems`: local copies on the page of the parent items it shows (all, or
/// those in `ids`), each hiding the item it overrides.
fn override_items(s: &mut Session, p: &Value) -> Result<Value> {
    let page = page_param(s, p, "layout.overrideParentItems")?;
    let wanted: Option<Vec<ItemId>> = super::ids_param(p, "ids");
    s.edit(|d, sel| {
        let all = parent_items(d, page).ok_or_else(|| bad("layout.overrideParentItems", "the page has no parent"))?;
        let (si, pi) = d.page_loc(page).ok_or_else(|| bad("layout.overrideParentItems", "no such page"))?;
        let picked: Vec<(ItemId, Vec2)> = all.into_iter().filter(|(i, _)| wanted.as_ref().is_none_or(|w| w.contains(i))).collect();
        if picked.is_empty() {
            return Ok(json!({"ids": []}));
        }
        let ids: Vec<ItemId> = picked.iter().map(|(i, _)| *i).collect();
        let src = d.clone();
        // Copies on the document spread (stories and images come along), base parents' first.
        let mut new = Vec::new();
        let mut names = super::object::CopiedFieldNames::default();
        for (id, off) in &picked {
            let copy = super::object::duplicate_from_sharing_names(d, &src, &[*id], SpreadRef::Doc(si), *off, &mut names)?;
            if let Some(nid) = copy.first() {
                if let Some(it) = d.item_mut(*nid) {
                    it.overrides = Some(*id);
                }
                new.push(*nid);
            }
        }
        let pg = &mut std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi];
        pg.overridden.extend(ids.iter().copied());
        retarget_to_overrides(d, si, pi);
        *sel = designcraft_doc::Selection::items(new.clone());
        Ok(json!({"ids": new.iter().map(|i| i.0).collect::<Vec<_>>()}))
    })
}

/// Point the buttons on a document spread at the overrides of the parent items they name, even
/// if the button and the target were overridden on different pages or in different steps. Prefer
/// the button's own page when a parent item is repeated. A button that names an object inside an
/// overridden one, in a group or anchored in text, keeps naming the parent's, unless both were
/// copied in one step.
fn retarget_to_overrides(d: &mut Document, si: usize, pi: usize) {
    let Some(sp) = d.spreads.get(si) else { return };
    let page_count = sp.pages.len();
    let maps: Vec<_> = (0..page_count).map(|page| overrides_on_page(d, si, page)).collect();
    let Some(changed) = maps.get(pi) else { return };
    let anchored = anchored_by_story(d);
    let sr = SpreadRef::Doc(si);
    // Count pages using each parent item, not just existing copies. When a parent page is
    // repeated in a spread, overriding one occurrence does not identify which occurrence a
    // button elsewhere meant. Count suppressed local occurrences too, so override and removal
    // order cannot turn a repeated parent into a unique target.
    let shown: Vec<HashSet<ItemId>> = (0..page_count).map(|page| d.shown_parent_items(sr, page).iter().map(|item| item.item.id).collect()).collect();
    let mut source_pages = HashMap::new();
    for (page, visible) in shown.iter().enumerate() {
        let mut sources = visible.clone();
        sources.extend(sp.pages[page].overridden.iter().copied());
        for parent in sources {
            *source_pages.entry(parent).or_insert(0usize) += 1;
        }
    }
    let mut updates = Vec::new();
    for (page, own) in maps.iter().enumerate() {
        let mut now = if page == pi { own.clone() } else { HashMap::new() };
        // If this page still shows (or has suppressed) the same parent item, a copy on another
        // page is not its replacement. Otherwise a copy can be the target only when its
        // parent item has a single occurrence on this spread.
        let mut local = d.overridden_parent_items(sr, page);
        local.extend(shown[page].iter().copied());
        let mut elsewhere: HashMap<ItemId, Option<ItemId>> = HashMap::new();
        for (_, map) in maps.iter().enumerate().filter(|(other, _)| *other != page) {
            // Existing buttons on other pages only need the overrides of the page just changed.
            // Still consider their other neighbours when deciding whether the target is unique.
            for (&parent, &copy) in map {
                if source_pages.get(&parent) == Some(&1) && !local.contains(&parent) && !own.contains_key(&parent) {
                    elsewhere
                        .entry(parent)
                        .and_modify(|found| {
                            if *found != Some(copy) {
                                *found = None;
                            }
                        })
                        .or_insert(Some(copy));
                }
            }
        }
        now.extend(elsewhere.into_iter().filter_map(|(parent, copy)| {
            let copy = copy?;
            (page == pi || changed.get(&parent) == Some(&copy)).then_some((parent, copy))
        }));
        if !now.is_empty() {
            updates.push((objects_on_page(d, si, page, &anchored), now));
        }
    }
    for (on_page, now) in updates {
        super::object::retarget_buttons(d, &on_page, &now);
    }
}

/// The replacements for parent items on one page, using the existing ownership and ordering rules.
fn overrides_on_page(d: &Document, si: usize, pi: usize) -> HashMap<ItemId, ItemId> {
    let Some((sp, pg)) = d.spreads.get(si).and_then(|sp| Some((sp, sp.pages.get(pi)?))) else { return HashMap::new() };
    // Each override with whether it lies on another page, and its place in id order: of several copies of one parent
    // item, the oldest on this page is the override.
    let mut overrides: Vec<(bool, ItemId, ItemId)> = Vec::new();
    for top in &sp.items {
        let page = sp.page_at_x(top.bounds().center().x);
        // An override moved off its page still stands in for the parent item there, unless that page has its own.
        let of_other_page = |id: &ItemId| page != Some(pi) && page.and_then(|p| sp.pages.get(p)).is_some_and(|p| p.overridden.contains(id));
        top.walk(&mut |it| {
            if let Some(parent) = it.overrides.filter(|id| pg.overridden.contains(id) && !of_other_page(id)) {
                overrides.push((page != Some(pi), it.id, parent));
            }
        });
    }
    overrides.sort_by_key(|(elsewhere, id, _)| (*elsewhere, *id));
    let mut now: HashMap<ItemId, ItemId> = HashMap::new();
    for (_, id, parent) in &overrides {
        now.entry(*parent).or_insert(*id);
    }
    now
}

/// The objects anchored in each story's text, by story.
fn anchored_by_story(d: &Document) -> HashMap<StoryId, Vec<&Item>> {
    let mut anchored: HashMap<StoryId, Vec<&Item>> = HashMap::new();
    for (story, it) in d.anchored_items() {
        anchored.entry(story).or_default().push(it);
    }
    anchored
}

/// The objects on page `pi` of spread `si`, with those inside them ([`parts`]).
fn objects_on_page(d: &Document, si: usize, pi: usize, anchored: &HashMap<StoryId, Vec<&Item>>) -> HashSet<ItemId> {
    let Some(sp) = d.spreads.get(si) else { return HashSet::new() };
    let on_page = sp.items.iter().filter(|top| sp.page_at_x(top.bounds().center().x) == Some(pi));
    on_page.flat_map(|top| parts(d, top, anchored)).map(|it| it.id).collect()
}

/// `it`, the objects inside it, and those anchored in the text that starts in any of them.
fn parts<'d>(d: &'d Document, it: &'d Item, anchored: &HashMap<StoryId, Vec<&'d Item>>) -> Vec<&'d Item> {
    let mut out: Vec<&Item> = Vec::new();
    it.walk(&mut |i| out.push(i));
    let mut read = HashSet::new();
    let mut at = 0;
    while let Some(i) = out.get(at).copied() {
        at += 1;
        if let Some(t) = i.text_frame()
            && d.story(t.story).is_some_and(|st| st.frames.first() == Some(&i.id))
            && read.insert(t.story)
        {
            out.extend(anchored.get(&t.story).into_iter().flatten());
        }
    }
    out
}

/// Items on a document page that override parent items.
fn overriding(d: &Document, page: usize) -> Vec<ItemId> {
    let Some((si, _)) = d.page_loc(page) else { return vec![] };
    d.spreads[si].items.iter().filter(|it| it.overrides.is_some() && d.page_of_item(it.id) == Some(page)).map(|it| it.id).collect()
}

fn remove_overrides(s: &mut Session, p: &Value) -> Result<Value> {
    let page = page_param(s, p, "layout.removeOverrides")?;
    s.edit(|d, sel| {
        let ids = overriding(d, page);
        // The buttons that stay on the spread name the parent items again where they named an override.
        // An object inside an override goes with it, and what named it is reported as broken.
        let anchored = anchored_by_story(d);
        let mut now: HashMap<ItemId, ItemId> = HashMap::new();
        for copy in ids.iter().filter_map(|id| d.item(*id)) {
            let Some(parent) = copy.overrides else { continue };
            now.insert(copy.id, parent);
        }
        let on_spread = d
            .page_loc(page)
            .map(|(si, _)| d.spreads[si].items.iter().flat_map(|top| parts(d, top, &anchored)).map(|it| it.id).collect())
            .unwrap_or_default();
        for id in &ids {
            d.remove_item(*id)?;
        }
        if let Some((si, pi)) = d.page_loc(page) {
            std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].overridden.clear();
        }
        super::object::retarget_buttons(d, &on_spread, &now);
        sel.items.retain(|i| !ids.contains(i));
        Ok(json!({"removed": ids.len()}))
    })
}

fn detach_all(s: &mut Session, p: &Value) -> Result<Value> {
    let page = page_param(s, p, "layout.detachAll")?;
    s.edit(|d, _| {
        let ids = overriding(d, page);
        for id in &ids {
            if let Some(it) = d.item_mut(*id) {
                it.overrides = None;
            }
        }
        Ok(json!({"detached": ids.len()}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_remove_and_detach_parent_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        // A folio frame on the parent.
        let r = s
            .execute(
                "frame.create",
                &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 720, 300, 750], "content": "text", "text": "Folio"}),
            )
            .unwrap();
        let parent_id = ItemId(r["id"].as_u64().unwrap());
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let ids = r["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 1);
        let copy = ItemId(ids[0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let it = d.item(copy).unwrap();
        assert_eq!(it.overrides, Some(parent_id));
        assert_eq!(d.page_of_item(copy), Some(1));
        let (si, pi) = d.page_loc(1).unwrap();
        assert_eq!(d.spreads[si].pages[pi].overridden, vec![parent_id]);
        // Its own story: editing it doesn't touch the parent's text.
        let sid = it.text_frame().unwrap().story;
        assert_ne!(Some(sid), d.item(parent_id).and_then(|p| p.text_frame()).map(|t| t.story));
        // Overriding again is a no-op.
        assert_eq!(s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap()["ids"].as_array().unwrap().len(), 0);
        // Detach keeps the copy as an ordinary item; remove deletes overrides only.
        s.execute("layout.detachAll", &json!({"page": 1})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(copy).unwrap().overrides, None);
        s.execute("layout.overrideParentItems", &json!({"page": 2})).unwrap();
        let r = s.execute("layout.removeOverrides", &json!({"page": 2})).unwrap();
        assert_eq!(r["removed"], 1);
        let d = s.doc().unwrap().doc.clone();
        let (si, pi) = d.page_loc(2).unwrap();
        assert!(d.spreads[si].pages[pi].overridden.is_empty());
        d.check().unwrap();
    }

    /// An item that parent B overrode and deleted doesn't show on the pages using B, so overriding
    /// all of them doesn't bring back a copy of it (#1469).
    #[test]
    fn an_item_a_parent_removed_is_not_overridden_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72.0, 72.0, 200.0, 200.0], "content": "unassigned"}))
            .unwrap();
        let a_item = ItemId(r["id"].as_u64().unwrap());
        s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        // B overrides A's item and the override is deleted: B's page keeps it in its list.
        let st = s.doc_mut().unwrap();
        std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut st.doc).parents[1]).pages[0].overridden.push(a_item);
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        assert_eq!(r["ids"], json!([]), "nothing on the page to override");
    }

    /// On a page whose parent B is based on A, A's items can be overridden too.
    #[test]
    fn override_items_from_a_base_parent() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let on = |s: &mut Session, index: usize, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": index}, "rect": rect, "content": "unassigned"})).unwrap();
            ItemId(r["id"].as_u64().unwrap())
        };
        let a_item = on(&mut s, 0, [72.0, 72.0, 200.0, 200.0]);
        let b_item = on(&mut s, 1, [300.0, 72.0, 400.0, 200.0]);
        s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1, "ids": [a_item.0]})).unwrap();
        let copy = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.item(copy).unwrap().overrides, Some(a_item));
        assert_eq!(d.page_of_item(copy), Some(1));
        let b = d.item(copy).unwrap().bounds();
        assert!((b.x0 - 72.0).abs() < 1e-9 && (b.y0 - 72.0).abs() < 1e-9, "{b:?}");
        // Overriding the rest picks up B's item only.
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let rest: Vec<ItemId> = r["ids"].as_array().unwrap().iter().map(|v| ItemId(v.as_u64().unwrap())).collect();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(rest.iter().map(|i| d.item(*i).unwrap().overrides).collect::<Vec<_>>(), vec![Some(b_item)]);
        d.check().unwrap();
    }

    /// B based on A, and B's page overrides one of A's items (as an IDML parent page's
    /// OverrideList does): that item doesn't show on pages using B, so it isn't copied there.
    #[test]
    fn override_skips_base_items_the_parent_page_overrides() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let on = |s: &mut Session, index: usize, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": index}, "rect": rect, "content": "unassigned"})).unwrap();
            ItemId(r["id"].as_u64().unwrap())
        };
        let hidden = on(&mut s, 0, [72.0, 72.0, 200.0, 200.0]);
        let shown = on(&mut s, 0, [72.0, 300.0, 200.0, 400.0]);
        let b_item = on(&mut s, 1, [300.0, 72.0, 400.0, 200.0]);
        s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        s.edit(|d, _| {
            std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].overridden.push(hidden);
            Ok(())
        })
        .unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1, "ids": [hidden.0]})).unwrap();
        assert_eq!(r["ids"], json!([]));
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let copies: Vec<Option<ItemId>> =
            r["ids"].as_array().unwrap().iter().map(|v| d.item(ItemId(v.as_u64().unwrap())).unwrap().overrides).collect();
        assert_eq!(copies, vec![Some(shown), Some(b_item)]);
        d.check().unwrap();
    }

    /// Facing pages: 2-page B based on 2-page A. Each document page offers only the items on its
    /// side of A, and the copy lands where the item showed: page 1 (a single right page at x 0)
    /// shows A's right-page items 612 pt to the left.
    #[test]
    fn override_base_items_on_facing_pages_keeps_their_place() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [0, 1, 2], "parent": "B"})).unwrap();
        let on_a = |s: &mut Session, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"})).unwrap();
            ItemId(r["id"].as_u64().unwrap())
        };
        let left = on_a(&mut s, [72.0, 72.0, 200.0, 200.0]);
        let right = on_a(&mut s, [684.0, 72.0, 812.0, 200.0]);
        let copy_of = |s: &mut Session, page: usize, id: ItemId| -> Option<ItemId> {
            let r = s.execute("layout.overrideParentItems", &json!({"page": page, "ids": [id.0]})).unwrap();
            r["ids"].as_array().unwrap().first().map(|v| ItemId(v.as_u64().unwrap()))
        };
        assert_eq!(copy_of(&mut s, 0, left), None, "A's left-page item does not show on a right page");
        let c = copy_of(&mut s, 0, right).unwrap();
        let x0 = |s: &Session, id: ItemId| s.doc().unwrap().doc.item(id).unwrap().bounds().x0;
        assert!((x0(&s, c) - 72.0).abs() < 1e-9, "{}", x0(&s, c));
        // Page 2 is the left page of the second spread, page 3 its right page at x 612.
        let c = copy_of(&mut s, 1, left).unwrap();
        assert!((x0(&s, c) - 72.0).abs() < 1e-9, "{}", x0(&s, c));
        assert_eq!(s.doc().unwrap().doc.page_of_item(c), Some(1));
        let c = copy_of(&mut s, 2, right).unwrap();
        assert!((x0(&s, c) - 684.0).abs() < 1e-9, "{}", x0(&s, c));
        assert_eq!(s.doc().unwrap().doc.page_of_item(c), Some(2));
        s.doc().unwrap().doc.check().unwrap();
    }
}
