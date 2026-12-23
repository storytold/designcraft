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
        // One naming context for the whole command: fields linked by name on purpose keep sharing
        // one name; fields already on the page keep theirs, so a separate override is renamed.
        let mut names = super::object::CopiedFieldNames::excluding(&ids);
        // Copies on the document spread (stories and images come along), base parents' first.
        let mut new = Vec::new();
        for (id, off) in &picked {
            let copy = super::object::duplicate_from_keeping_field_names(d, &src, &[*id], SpreadRef::Doc(si), *off, &mut names)?;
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

/// Point the buttons on page `pi` of spread `si` at the page's overrides of the parent items they
/// name, also for buttons and overrides that were there before. A button that names an object inside
/// an overridden one, in a group or anchored in text, keeps naming the parent's, unless both were
/// copied in one step.
fn retarget_to_overrides(d: &mut Document, si: usize, pi: usize) {
    let Some((sp, pg)) = d.spreads.get(si).and_then(|sp| Some((sp, sp.pages.get(pi)?))) else { return };
    let anchored = anchored_by_story(d);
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
    let on_page = objects_on_page(d, si, pi, &anchored);
    super::object::retarget_buttons(d, &on_page, &now);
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
        // The buttons that stay on the page name the parent items again where they named an override. An object inside an
        // override goes with it, and what named it is reported as broken.
        let anchored = anchored_by_story(d);
        let mut now: HashMap<ItemId, ItemId> = HashMap::new();
        for copy in ids.iter().filter_map(|id| d.item(*id)) {
            let Some(parent) = copy.overrides else { continue };
            now.insert(copy.id, parent);
        }
        let on_page = d.page_loc(page).map(|(si, pi)| objects_on_page(d, si, pi, &anchored)).unwrap_or_default();
        for id in &ids {
            d.remove_item(*id)?;
        }
        if let Some((si, pi)) = d.page_loc(page) {
            std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].overridden.clear();
        }
        super::object::retarget_buttons(d, &on_page, &now);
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

    /// The parent item is hidden on a page that overrides it and the override is exported as the
    /// page's own item, so its form field keeps its name.
    #[test]
    fn overriding_a_parent_form_field_keeps_its_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72.0, 72.0, 200.0, 120.0], "content": "unassigned"}))
            .unwrap();
        let parent = ItemId(r["id"].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [parent.0], "kind": "textField", "name": "Email"})).unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let copy = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let name = |id| d.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.name.as_str());
        assert_eq!(name(parent), Some("Email"));
        assert_eq!(name(copy), Some("Email"), "the override keeps the field name");
        d.check().unwrap();
    }

    /// Export of a parent form field used on two pages with one page overridden: PDF export writes
    /// no widget for the parent item, so only the override is a field. It keeps the name the user
    /// set, and editing it changes only that page's copy, not the parent item. When both pages
    /// override the field, each page is its own field: the first copy keeps the name and the
    /// second copy gets a fresh name (#4228).
    #[test]
    fn overriding_a_parent_form_field_exports_one_widget_with_its_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72.0, 72.0, 200.0, 120.0], "content": "unassigned"}))
            .unwrap();
        let parent = ItemId(r["id"].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [parent.0], "kind": "textField", "name": "Email", "value": "parent@example.com"})).unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let copy = ItemId(r["ids"][0].as_u64().unwrap());
        let export = |s: &mut Session| {
            let r = s.execute("file.exportPdf", &json!({})).unwrap();
            String::from_utf8_lossy(&super::super::file::base64_decode(r["base64"].as_str().unwrap())).into_owned()
        };
        let pdf = export(&mut s);
        assert_eq!(pdf.matches("/Subtype/Widget").count(), 1, "only the override is a widget");
        assert!(pdf.contains("/T(Email)"), "the override keeps the field name");
        assert!(!pdf.contains("Email 2"), "the override is not renamed");

        // Editing the override changes only the override's field; the parent keeps its value.
        s.execute("form.set", &json!({"ids": [copy.0], "value": "override@example.com"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let value = |id| d.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.value.clone());
        assert_eq!(value(parent).as_deref(), Some("parent@example.com"));
        assert_eq!(value(copy).as_deref(), Some("override@example.com"));
        let pdf = export(&mut s);
        assert_eq!(pdf.matches("/Subtype/Widget").count(), 1, "the parent's field is still not a widget");
        assert!(pdf.contains("/V(override@example.com)"), "the exported field has the override's value");

        // Both pages overriding the field: the second copy gets a fresh name, so the two pages
        // are separate fields with their own values.
        let r = s.execute("layout.overrideParentItems", &json!({"page": 0})).unwrap();
        let other = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let field_name = |id| d.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.name.clone());
        assert_eq!(field_name(copy).as_deref(), Some("Email"));
        assert_eq!(field_name(other).as_deref(), Some("Email 2"), "the second override gets its own name");
        let pdf = export(&mut s);
        assert_eq!(pdf.matches("/Subtype/Widget").count(), 2, "each override is a widget");
        assert_eq!(pdf.matches("/T(Email)").count(), 1, "the first override keeps the field name");
        assert_eq!(pdf.matches("/T(Email 2)").count(), 1, "the second override has its own name");
        assert!(pdf.contains("/V(override@example.com)"), "the first override keeps its value");
        assert!(pdf.contains("/V(parent@example.com)"), "the second override keeps the parent value");
    }

    /// An override keeps the parent's name only when no unrelated field in the document holds it.
    #[test]
    fn overriding_a_parent_form_field_keeps_an_unrelated_field_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72.0, 72.0, 200.0, 120.0], "content": "unassigned"}))
            .unwrap();
        let parent = ItemId(r["id"].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [parent.0], "kind": "textField", "name": "Email", "value": "parent@example.com"})).unwrap();
        // An ordinary page field already uses the name `Email`.
        let r = s.execute("frame.create", &json!({"rect": [72.0, 300.0, 200.0, 420.0], "content": "unassigned"})).unwrap();
        let page_field = ItemId(r["id"].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [page_field.0], "kind": "textField", "name": "Email", "value": "page@example.com"})).unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let copy = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let name = |id| d.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.name.clone());
        assert_eq!(name(page_field).as_deref(), Some("Email"), "the page field keeps its name");
        assert_eq!(name(copy).as_deref(), Some("Email 2"), "the override does not share the page field's name");
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        let pdf = String::from_utf8_lossy(&super::super::file::base64_decode(r["base64"].as_str().unwrap())).into_owned();
        assert_eq!(pdf.matches("/T(Email)").count(), 1);
        assert_eq!(pdf.matches("/T(Email 2)").count(), 1);
        assert!(pdf.contains("/V(page@example.com)"));
        assert!(pdf.contains("/V(parent@example.com)"));
    }

    /// Two parent items whose fields share a name on purpose stay linked when one override command
    /// overrides both; a separate override command still gets its own name (#4228).
    #[test]
    fn overriding_linked_parent_fields_keeps_their_shared_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        for rect in [[72.0, 72.0, 200.0, 120.0], [72.0, 160.0, 200.0, 208.0]] {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"})).unwrap();
            let parent = ItemId(r["id"].as_u64().unwrap());
            s.execute("form.set", &json!({"ids": [parent.0], "kind": "textField", "name": "Email"})).unwrap();
        }
        let field_name = |s: &Session, id: ItemId| s.doc().unwrap().doc.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.name.clone());
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap();
        let copies: Vec<ItemId> = r["ids"].as_array().unwrap().iter().map(|v| ItemId(v.as_u64().unwrap())).collect();
        assert_eq!(copies.len(), 2);
        assert_eq!(field_name(&s, copies[0]).as_deref(), Some("Email"));
        assert_eq!(field_name(&s, copies[1]).as_deref(), Some("Email"), "the linked pair keeps one name");

        // A separate override command on another page sees the first copies' name, so it renames.
        let r = s.execute("layout.overrideParentItems", &json!({"page": 0})).unwrap();
        let others: Vec<ItemId> = r["ids"].as_array().unwrap().iter().map(|v| ItemId(v.as_u64().unwrap())).collect();
        assert_eq!(others.len(), 2);
        assert_eq!(field_name(&s, others[0]).as_deref(), Some("Email 2"));
        assert_eq!(field_name(&s, others[1]).as_deref(), Some("Email 2"), "the second override keeps the pair linked");
    }

    /// A parent template that no document page shows is not exported, so its field name does not
    /// rename an override (#4228).
    #[test]
    fn overriding_does_not_use_an_unused_parent_template_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72.0, 72.0, 200.0, 120.0], "content": "unassigned"}))
            .unwrap();
        let parent = ItemId(r["id"].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [parent.0], "kind": "textField", "name": "Email"})).unwrap();
        // B is based on no page and only holds a field named `Email`.
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 1}, "rect": [72.0, 72.0, 200.0, 120.0], "content": "unassigned"}))
            .unwrap();
        let unused = ItemId(r["id"].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [unused.0], "kind": "textField", "name": "Email"})).unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 0})).unwrap();
        let copy = ItemId(r["ids"][0].as_u64().unwrap());
        let name = s.doc().unwrap().doc.item(copy).and_then(|it| it.form_field.as_ref()).map(|f| f.name.clone());
        assert_eq!(name.as_deref(), Some("Email"), "the unused parent's name does not force a rename");
    }

    /// A facing parent spread's unshown page does not reserve a field name on an override (#4228).
    #[test]
    fn overriding_ignores_fields_on_an_unshown_parent_page() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        let on_parent = |s: &mut Session, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"})).unwrap();
            let id = ItemId(r["id"].as_u64().unwrap());
            s.execute("form.set", &json!({"ids": [id.0], "kind": "textField", "name": "Email"})).unwrap();
            id
        };
        let shown = on_parent(&mut s, [72.0, 72.0, 200.0, 120.0]);
        let hidden = on_parent(&mut s, [684.0, 72.0, 812.0, 120.0]);
        // Page 2 (index 1) is a left page and the only page using parent A: it shows the parent's
        // left page only, so the parent's right-page field never shows.
        s.execute("layout.pages.applyParent", &json!({"pages": [0, 2], "parent": null})).unwrap();
        let r = s.execute("layout.overrideParentItems", &json!({"page": 1, "ids": [shown.0]})).unwrap();
        let copy = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let name = |id| d.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.name.clone());
        assert_eq!(name(hidden).as_deref(), Some("Email"));
        assert_eq!(name(copy).as_deref(), Some("Email"), "the unshown right-page field does not force a rename");
    }

    /// A parent item that a page override hides does not reserve a field name (#4228).
    #[test]
    fn overriding_ignores_fields_on_a_hidden_parent_item() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let on_parent = |s: &mut Session, rect: [f64; 4]| {
            let r = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"})).unwrap();
            let id = ItemId(r["id"].as_u64().unwrap());
            s.execute("form.set", &json!({"ids": [id.0], "kind": "textField", "name": "Email"})).unwrap();
            id
        };
        let a = on_parent(&mut s, [72.0, 72.0, 200.0, 120.0]);
        let b = on_parent(&mut s, [72.0, 160.0, 200.0, 208.0]);
        // Page 1 overrides A; the user renames its copy, so no visible field uses `Email`.
        let r = s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": [a.0]})).unwrap();
        let copy_a = ItemId(r["ids"][0].as_u64().unwrap());
        s.execute("form.set", &json!({"ids": [copy_a.0], "kind": "textField", "name": "Work"})).unwrap();
        // Overriding B now: the hidden parent A does not reserve `Email`.
        let r = s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": [b.0]})).unwrap();
        let copy_b = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let name = |id| d.item(id).and_then(|it| it.form_field.as_ref()).map(|f| f.name.clone());
        assert_eq!(name(copy_a).as_deref(), Some("Work"));
        assert_eq!(name(copy_b).as_deref(), Some("Email"), "the hidden parent field does not force a rename");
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
