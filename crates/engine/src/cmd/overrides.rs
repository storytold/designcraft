//! Parent item overrides (Layout › Pages): copy parent-page items onto a document page so they
//! can be edited there (the parent's version is hidden on that page), remove those local
//! overrides, or detach them from the parent.

use std::collections::HashMap;

use designcraft_doc::{Document, ItemId, SpreadRef};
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
        let order = parent_order(d, si);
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
        restack_behind_page_objects(d, (si, pi), &new, &order);
        let pg = &mut std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi];
        pg.overridden.extend(ids.iter().copied());
        *sel = designcraft_doc::Selection::items(new.clone());
        Ok(json!({"ids": new.iter().map(|i| i.0).collect::<Vec<_>>()}))
    })
}

/// Where each item of the parents behind each page of spread `si` is in the stacking order of that page (back to
/// front), the items already overridden included: their copies are on the spread.
fn parent_order(d: &Document, si: usize) -> HashMap<(usize, ItemId), usize> {
    let pages = d.spreads.get(si).map_or(0, |sp| sp.pages.len());
    let on = move |pi: usize| {
        let parents = d.shown_parent_pages(SpreadRef::Doc(si), pi).into_iter().filter_map(move |(ppi, _)| d.parents.get(ppi));
        parents.flat_map(|parent| parent.items.iter()).enumerate().map(move |(i, it)| ((pi, it.id), i))
    };
    (0..pages).flat_map(on).collect()
}

/// Overriding leaves the page looking as it did. A parent item is drawn behind the page's own
/// objects on its layer, so each new copy in `new` (added at the front, for page `page` of spread `si`)
/// goes behind them: before the first item of its layer that is neither a copy of a parent item
/// drawn below it (parent items are drawn page by page, each page's in `order`) nor one whose place isn't known.
fn restack_behind_page_objects(d: &mut Document, (si, page): (usize, usize), new: &[ItemId], order: &HashMap<(usize, ItemId), usize>) {
    let sp = std::sync::Arc::make_mut(&mut d.spreads[si]);
    let (copies, mut rest): (Vec<_>, Vec<_>) = sp.items.iter().cloned().partition(|it| new.contains(&it.id));
    let place = |page: usize, source: ItemId| order.get(&(page, source)).map(|i| (page, *i));
    for copy in copies {
        let own = copy.overrides.and_then(|source| place(page, source)).unwrap_or((page, usize::MAX));
        let at = rest.iter().position(|it| {
            it.layer == copy.layer
                && it
                    .overrides
                    .is_none_or(|source| sp.page_at_x(it.bounds().center().x).and_then(|pi| place(pi, source)).is_some_and(|other| other > own))
        });
        rest.insert(at.unwrap_or(rest.len()), copy);
    }
    sp.items = rest.into();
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
        for id in &ids {
            d.remove_item(*id)?;
        }
        if let Some((si, pi)) = d.page_loc(page) {
            std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].overridden.clear();
        }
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

    /// Overriding keeps the page as it looked: a parent's background goes behind the page's own
    /// objects (the parent item was drawn behind them), and parent items overridden one at a time
    /// keep the parent's stacking order among themselves.
    #[test]
    fn overridden_parent_items_stay_behind_the_page_objects() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let on_parent = |s: &mut Session, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect})).unwrap();
            ItemId(r["id"].as_u64().unwrap())
        };
        let background = on_parent(&mut s, [0.0, 0.0, 612.0, 792.0]);
        let band = on_parent(&mut s, [0.0, 300.0, 612.0, 400.0]);
        let page_box = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap());
        let stack = |s: &Session| s.doc().unwrap().doc.spreads[0].items.iter().map(|it| it.id).collect::<Vec<_>>();
        let copy_of = |s: &Session, source: ItemId| s.doc().unwrap().doc.spreads[0].items.iter().find(|it| it.overrides == Some(source)).unwrap().id;
        // The band first, then the background behind it.
        s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": [band.0]})).unwrap();
        s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": [background.0]})).unwrap();
        let order = stack(&s);
        let at = |id: ItemId| order.iter().position(|i| *i == id).unwrap();
        let (bg, bd) = (copy_of(&s, background), copy_of(&s, band));
        assert!(at(bg) < at(bd) && at(bd) < at(page_box), "back to front: background, band, the page's box: {order:?}");
        // Overriding everything at once on a fresh page does the same.
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("layout.overrideParentItems", &json!({"page": 0})).unwrap();
        let order = stack(&s);
        let at = |id: ItemId| order.iter().position(|i| *i == id).unwrap();
        assert!(at(copy_of(&s, background)) < at(copy_of(&s, band)) && at(copy_of(&s, band)) < at(page_box), "{order:?}");
        s.doc().unwrap().doc.check().unwrap();
    }

    /// The parent items of a spread are drawn page by page, whatever their order on a facing parent: overriding them
    /// in either order leaves the right page's over the left page's where the two meet.
    #[test]
    fn overridden_items_of_facing_pages_keep_the_order_of_the_pages() {
        for first in [1, 2] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
            let w = s.doc().unwrap().doc.parents[0].pages[0].width;
            let on_parent = |s: &mut Session, x0: f64, x1: f64| {
                let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [x0, 100.0, x1, 300.0]})).unwrap();
                ItemId(r["id"].as_u64().unwrap())
            };
            // The right page's is the older one; both reach over the spine.
            let left_edge = s.doc().unwrap().doc.parents[0].pages[0].x;
            let right = on_parent(&mut s, left_edge + w - 50.0, left_edge + 2.0 * w - 100.0);
            let left = on_parent(&mut s, left_edge + 100.0, left_edge + w + 50.0);
            for page in [first, 3 - first] {
                s.execute("layout.overrideParentItems", &json!({"page": page})).unwrap();
            }
            let sources: Vec<_> = s.doc().unwrap().doc.spreads[1].items.iter().filter_map(|it| it.overrides).collect();
            assert_eq!(sources, [left, right], "page {first} first");
        }
    }

    /// Only the objects of its own layer count for a copy's place: one of another layer sent to the back is not in the
    /// way of the parent's order.
    #[test]
    fn an_object_of_another_layer_does_not_change_the_order_of_overridden_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let on_parent = |s: &mut Session, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect})).unwrap();
            ItemId(r["id"].as_u64().unwrap())
        };
        let background = on_parent(&mut s, [0.0, 0.0, 612.0, 792.0]);
        let band = on_parent(&mut s, [0.0, 300.0, 612.0, 400.0]);
        s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": [background.0]})).unwrap();
        s.execute("layer.new", &json!({"name": "Notes"})).unwrap();
        let note = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            // At the very back of the spread's list, as an imported document can have it.
            let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
            let mut items: Vec<_> = sp.items.iter().cloned().collect();
            items.sort_by_key(|it| it.id.0 != note);
            sp.items = items.into();
            Ok(())
        })
        .unwrap();
        let d = &s.doc().unwrap().doc;
        assert_ne!(d.item(ItemId(note)).map(|it| it.layer), d.item(background).map(|it| it.layer));
        s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": [band.0]})).unwrap();
        let sources: Vec<_> = s.doc().unwrap().doc.spreads[0].items.iter().filter_map(|it| it.overrides).collect();
        assert_eq!(sources, [background, band]);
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
