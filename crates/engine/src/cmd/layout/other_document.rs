//! Pages to and from another open document: the pages (size, margins, columns, guides) with their
//! objects and what those need there: stories, graphics, swatches, styles, layers and parents.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use designcraft_doc::{Content, Document, Item, ItemId, LayerId, PageId, SpreadId, SpreadRef, Story, StoryId, StyleKind};
use designcraft_geom::Vec2;

use super::registry::{apply_parent_pages, distinct_pages};
use super::{CommandSpec, Result, Session, Value, bad, cmd, json};
use crate::cmd::object::CopiedFieldNames;

const MOVE: &str = "layout.pages.moveToDocument";
const COPY: &str = "layout.pages.copyFromDocument";

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            noundo "layout.pages.moveToDocument",
            "Move Pages to Document…",
            ["Layout", "Pages"],
            None,
            "{pages: [0-based page indices] | 1-based range string (\"1-3, 5\", \"all\"), document: index of the open document they go to (not this one), before?: 0-based page index of that document (0: at the start), after?: 0-based page index of that document (neither: at the end), deleteAfterMoving?: bool (default true; false copies them)} → {document, page: the first of them there (0-based), pages: how many, droppedActions?: button actions the copies lost because what they act on stayed in this document, warnings?: [the shortcuts of incoming cell and table styles that were not kept]} — with their objects, and the styles, swatches, graphics, layers and parents those use that the other document lacks (one of the same name there is used as it is; an incoming cell or table style loses a shortcut that is not a valid chord, or that a style there or an earlier incoming style holds); an undo step in each document",
            has_other_document,
            move_to_document
        ),
        cmd!(
            "layout.pages.copyFromDocument",
            "Copy Pages from Document",
            [],
            None,
            "{document: index of the open document they come from (not this one), pages: [0-based page indices of that document] | 1-based range string, before?: 0-based page index (0: at the start), after?: 0-based page index (neither: at the end)} → {page: the first copy (0-based), pages: how many, droppedActions?: as `layout.pages.moveToDocument`, warnings?: [the shortcuts of incoming cell and table styles that were not kept]} — as `layout.pages.moveToDocument` brings them",
            has_other_document,
            copy_from_document
        ),
    ]
}

fn has_other_document(s: &Session) -> std::result::Result<(), String> {
    match s.documents().len() {
        0 => Err("no document".into()),
        1 => Err("open another document".into()),
        _ => Ok(()),
    }
}

/// The `document` parameter: another open document than the active one.
fn other_document(id: &str, s: &Session, p: &Value) -> Result<usize> {
    let i = p.get("document").and_then(Value::as_u64).ok_or_else(|| bad(id, "`document` is the index of an open document"))?;
    let i = usize::try_from(i).unwrap_or(usize::MAX);
    if i >= s.documents().len() {
        return Err(bad(id, format!("no open document {i} (there are {})", s.documents().len())));
    }
    if Some(i) == s.active_index() {
        return Err(bad(id, "`document` names this document: use layout.pages.move"));
    }
    Ok(i)
}

/// Where in a document of `count` pages the pages go: the gap before `before`, after `after`, or
/// at the end.
fn insert_at(id: &str, count: usize, p: &Value) -> Result<usize> {
    let index = |key: &str, max: usize| -> Result<Option<usize>> {
        let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
        v.as_u64()
            .and_then(|u| usize::try_from(u).ok())
            .filter(|&i| i <= max)
            .map(Some)
            .ok_or_else(|| bad(id, format!("`{key}` must be a page index 0..={max} of the document the pages go to, not {v}")))
    };
    match (index("before", count)?, index("after", count.saturating_sub(1))?) {
        (Some(_), Some(_)) => Err(bad(id, "give `before` or `after`, not both")),
        (Some(b), None) => Ok(b),
        (None, Some(a)) => Ok(a.saturating_add(1)),
        (None, None) => Ok(count),
    }
}

fn move_to_document(s: &mut Session, p: &Value) -> Result<Value> {
    let from = s.active_index().ok_or_else(|| bad(MOVE, "no document"))?;
    let to = other_document(MOVE, s, p)?;
    let count = s.doc()?.doc.page_count();
    let pages = apply_parent_pages(MOVE, count, p)?;
    if pages.is_empty() {
        return Err(bad(MOVE, "`pages` names no page"));
    }
    let delete = match p.get("deleteAfterMoving") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(MOVE, format!("`deleteAfterMoving` is true or false, not {v}")))?,
    };
    if delete && distinct_pages(&pages) >= count {
        return Err(bad(MOVE, "a document keeps at least one page: leave one here, or copy the pages (deleteAfterMoving: false)"));
    }
    // A copy of a previewed state would outlive the preview, a deletion would be taken back with it.
    if s.doc()?.interaction.is_some() {
        return Err(bad(MOVE, "this document has a change in progress: finish or cancel it first"));
    }
    if s.documents().get(to).is_some_and(|st| st.interaction.is_some()) {
        return Err(bad(MOVE, "the other document has a change in progress: finish or cancel it first"));
    }
    let dest_count = s.documents().get(to).map_or(0, |st| st.doc.page_count());
    let at = insert_at(MOVE, dest_count, p)?;
    // Only this command stays in the journal, so a replay of it moves the pages once.
    let journal = s.journal.len();
    // Switching documents empties the place cursor and the find scope of this one: they come back.
    let (loaded, queue, find) = (s.loaded.take(), std::mem::take(&mut s.loaded_queue), s.find_context.take());
    let placing = s.tool_id() == "placeGun";
    // The copy is an undo step of the other document, the deletion one of this.
    s.set_active(to);
    let copied = s.execute(COPY, &json!({"document": from, "pages": pages, "before": at}));
    s.set_active(from);
    (s.loaded, s.loaded_queue, s.find_context) = (loaded, queue, find);
    if placing {
        s.set_tool("placeGun");
    }
    let done = copied.and_then(|copied| {
        if delete && let Err(e) = s.execute("layout.pages.delete", &json!({"pages": pages})) {
            return Err(bad(MOVE, format!("the pages were copied to the other document but not deleted here: {e}")));
        }
        Ok(copied)
    });
    s.journal.truncate(journal);
    let copied = done?;
    let mut out = json!({"document": to, "page": copied["page"], "pages": copied["pages"]});
    if let Some(n) = copied.get("droppedActions") {
        out["droppedActions"] = n.clone();
    }
    if let Some(w) = copied.get("warnings") {
        out["warnings"] = w.clone();
    }
    Ok(out)
}

fn copy_from_document(s: &mut Session, p: &Value) -> Result<Value> {
    let from = other_document(COPY, s, p)?;
    let src = s.documents().get(from).map(|st| st.doc.clone()).ok_or_else(|| bad(COPY, "no such document"))?;
    let pages = apply_parent_pages(COPY, src.page_count(), p)?;
    if pages.is_empty() {
        return Err(bad(COPY, "`pages` names no page"));
    }
    // A change in progress shows its preview in the document: that is not what the pages hold.
    if s.documents().get(from).is_some_and(|st| st.interaction.is_some()) {
        return Err(bad(COPY, "the other document has a change in progress: finish or cancel it first"));
    }
    let at = insert_at(COPY, s.doc()?.doc.page_count(), p)?;
    // A cancelled preview would take the copy back with it.
    if s.doc()?.interaction.is_some() {
        return Err(bad(COPY, "this document has a change in progress: finish or cancel it first"));
    }
    let source = crate::cmd::object::CopySource::other(&src, s.documents().get(from).and_then(|st| st.path.as_deref()), s.doc()?.path.as_deref());
    s.edit(|d, _| {
        let mut op = CopiedFieldNames::from_source(source);
        let (page, warnings) = copy_pages(d, &src, &pages, at, &mut op)?;
        let mut out = crate::cmd::object::with_dropped_actions(json!({"page": page, "pages": distinct_pages(&pages)}), &op);
        // Only when a shortcut was not kept.
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        Ok(out)
    })
}

/// Copy pages `pages` of `src` (in their order) into `d` before its page `at`, with the objects on
/// them and what those need; returns the index of the first copy and a sentence for each shortcut
/// of an incoming style that was not kept. `op` names `src` for the copies' button actions and
/// counts the ones they lost.
pub(super) fn copy_pages(d: &mut Document, src: &Document, pages: &[usize], at: usize, op: &mut CopiedFieldNames) -> Result<(usize, Vec<String>)> {
    let mut pages = pages.to_vec();
    pages.sort_unstable();
    pages.dedup();
    if let Some(&gone) = pages.iter().find(|&&p| p >= src.page_count()) {
        return Err(bad(COPY, format!("no page {gone} in that document")));
    }
    // The copies are made from a version of `src` whose copied objects name this document's layers.
    let copied_parents = parents_to_copy(d, src, &pages);
    let mut src = src.clone();
    adopt_layers(d, &mut src, &pages, &copied_parents);
    let src = &src;
    // One operation for the parents and the pages, so a button on one can name an object on the other.
    let (parents, parent_items, mut stories) = adopt_parents(d, src, &pages, op)?;

    // The pages, one by one in their order, with the size, margins and columns they had.
    let mut copies: Vec<(usize, PageId)> = Vec::with_capacity(pages.len());
    for (k, &abs) in pages.iter().enumerate() {
        let parent = src.page(abs).and_then(|pg| pg.parent).and_then(|id| parents.get(&id).copied());
        let after = at.saturating_add(k).checked_sub(1);
        let id = d.insert_pages(after, 1, parent)?.first().copied().ok_or_else(|| bad(COPY, "inserting a page failed"))?;
        copies.push((abs, id));
    }
    for &(abs, id) in &copies {
        let Some(from) = src.page(abs) else { continue };
        // The other pages of its spread keep their objects and guides when its width changes.
        if let Some((si, pi)) = page_loc_by_id(d, id) {
            super::pages::resize_spread_page(d, SpreadRef::Doc(si), pi, Some(from.width), Some(from.height), 0);
        }
        let Some((si, pi)) = page_loc_by_id(d, id) else { continue };
        let pg = &mut Arc::make_mut(&mut d.spreads[si]).pages[pi];
        let columns = pg.columns_from(from);
        (pg.margins, pg.local_margins, pg.columns, pg.liquid) = (from.margins, from.local_margins, columns, from.liquid);
        (pg.show_parent_items, pg.show_parent_overlay, pg.transition, pg.view_rotation) =
            (from.show_parent_items, from.show_parent_overlay, from.transition, from.view_rotation);
        pg.overridden = from.overridden.iter().filter_map(|i| parent_items.get(i).copied()).collect();
    }
    // A page that follows its parent's margins and columns takes the ones of the parent it has here.
    d.sync_parent_margins();
    // Guides and objects once every copy has its final place on its spread.
    let mut placed = Vec::new();
    for &(abs, id) in &copies {
        let (Some((ssi, spi)), Some((si, pi))) = (src.page_loc(abs), page_loc_by_id(d, id)) else { continue };
        let (Some(from_sp), Some(from)) = (src.spreads.get(ssi), src.page(abs)) else { continue };
        let sp = Arc::make_mut(&mut d.spreads[si]);
        let pg = &mut sp.pages[pi];
        let dx = pg.x - from.x;
        pg.guides = from.guides.clone();
        for g in pg.guides.iter_mut().filter(|g| g.orientation == designcraft_doc::Orientation::Vertical) {
            g.position += dx;
        }
        for it in from_sp.items.iter().filter(|it| from_sp.page_at_x(it.bounds().center().x) == Some(spi)) {
            placed.push((it.id, SpreadRef::Doc(si), Vec2::new(dx, 0.0)));
        }
    }
    let (new, page_stories) = crate::cmd::object::duplicate_from_other_with_story_map(d, src, &placed, op)?;
    // Cross-references between the pages' text and the parents' follow the copies.
    stories.extend(page_stories);
    crate::cmd::object::retarget_copied_xrefs(d, src, &stories);
    // A local copy of a parent object follows the copied parent's object, or none.
    for id in &new {
        if let Some(it) = d.item_mut(*id) {
            walk_mut(it, &mut |i| i.overrides = i.overrides.and_then(|o| parent_items.get(&o).copied()), 0);
        }
    }
    let mut roots = new;
    let copies_of_parents: HashSet<SpreadId> = copied_parents.iter().filter_map(|id| parents.get(id).copied()).collect();
    roots.extend(d.parents.iter().filter(|sp| copies_of_parents.contains(&sp.id)).flat_map(|sp| sp.items.iter().map(|it| it.id)));
    let dropped = adopt_styles(d, src, &roots)?;
    let first = copies
        .first()
        .and_then(|(_, id)| d.pages().find(|(_, _, pg)| pg.id == *id).map(|(abs, _, _)| abs))
        .ok_or_else(|| bad(COPY, "inserting a page failed"))?;
    Ok((first, dropped))
}

/// Change `it` and its members, down to [`MAX_DEPTH`] groups.
fn walk_mut(it: &mut Item, f: &mut impl FnMut(&mut Item), depth: usize) {
    f(it);
    if depth >= MAX_DEPTH {
        return;
    }
    for c in it.children_mut().into_iter().flatten() {
        walk_mut(Arc::make_mut(c), f, depth + 1);
    }
}

fn page_loc_by_id(d: &Document, id: PageId) -> Option<(usize, usize)> {
    d.spreads.iter().enumerate().find_map(|(si, sp)| sp.pages.iter().position(|pg| pg.id == id).map(|pi| (si, pi)))
}

/// Point the objects of `src` that are copied into `d` (on the spreads of `pages`, on the parents
/// `parents`, and anchored in their text) at the layer of their layer's name in `d`, adding the
/// layers they use that `d` has none of that name for (above its own, in `src`'s order).
fn adopt_layers(d: &mut Document, src: &mut Document, pages: &[usize], parents: &[SpreadId]) {
    let theirs = src.layers.clone();
    let mut map: HashMap<LayerId, LayerId> = HashMap::new();
    let mut added: Vec<(usize, designcraft_doc::Layer)> = Vec::new();
    let fallback = d.default_layer();
    let mut layer_of = |l: LayerId, d: &mut Document| -> LayerId {
        if let Some(m) = map.get(&l) {
            return *m;
        }
        let Some((k, layer)) = theirs.iter().enumerate().find(|(_, x)| x.id == l) else { return fallback };
        let m = match d.layers.iter().find(|m| m.name == layer.name) {
            Some(m) => m.id,
            None => {
                let id = LayerId(d.alloc());
                added.push((k, designcraft_doc::Layer { id, ..layer.clone() }));
                id
            }
        };
        map.insert(l, m);
        m
    };
    let mut on_pages: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for loc in pages.iter().filter_map(|&p| src.page_loc(p)) {
        on_pages.entry(loc.0).or_default().insert(loc.1);
    }
    let parents: Vec<usize> = parents.iter().filter_map(|id| src.parent_index(*id)).collect();
    // The guides of those pages and of the parents' pages follow their layers too; a guide on no
    // layer of `src` stays on none.
    let mut guides = |gs: &mut [designcraft_doc::Guide], d: &mut Document| {
        for g in gs {
            g.layer = g.layer.filter(|l| theirs.iter().any(|x| x.id == *l)).map(|l| layer_of(l, d));
        }
    };
    for (si, pis) in &on_pages {
        let Some(sp) = src.spreads.get_mut(*si) else { continue };
        for pg in Arc::make_mut(sp).pages.iter_mut().enumerate().filter(|(pi, _)| pis.contains(pi)).map(|(_, pg)| pg) {
            guides(&mut pg.guides, d);
        }
    }
    for &k in &parents {
        let Some(sp) = src.parents.get_mut(k) else { continue };
        for pg in &mut Arc::make_mut(sp).pages {
            guides(&mut pg.guides, d);
        }
    }
    let mut stories: Vec<StoryId> = Vec::new();
    let mut remap = |it: &mut Item, d: &mut Document, stories: &mut Vec<StoryId>| {
        walk_mut(
            it,
            &mut |i| {
                i.layer = layer_of(i.layer, d);
                if let Content::Text(tf) = &i.content {
                    stories.push(tf.story);
                }
            },
            0,
        );
    };
    // The objects on those pages (each on the page its centre is over), and all of the parents'.
    for (si, pis) in &on_pages {
        let Some(sp) = src.spreads.get_mut(*si) else { continue };
        let sp = Arc::make_mut(sp);
        let copied: Vec<bool> = sp.items.iter().map(|it| sp.page_at_x(it.bounds().center().x).is_some_and(|pi| pis.contains(&pi))).collect();
        for (it, copied) in sp.items.iter_mut().zip(copied) {
            if copied {
                remap(Arc::make_mut(it), d, &mut stories);
            }
        }
    }
    for k in parents {
        let Some(sp) = src.parents.get_mut(k) else { continue };
        for it in &mut Arc::make_mut(sp).items {
            remap(Arc::make_mut(it), d, &mut stories);
        }
    }
    let mut seen: HashSet<StoryId> = HashSet::new();
    while let Some(sid) = stories.pop() {
        if !seen.insert(sid) {
            continue;
        }
        let Some(st) = src.story_mut(sid) else { continue };
        let mut found = Vec::new();
        story_items_mut(st, &mut |it| remap(it, d, &mut found), 0);
        stories.extend(found);
    }
    added.sort_by_key(|(k, _)| *k);
    d.layers.splice(0..0, added.into_iter().map(|(_, l)| l));
}

/// Change the objects anchored in `st`, in its tables and in its notes, down to [`MAX_DEPTH`] levels.
fn story_items_mut(st: &mut Story, f: &mut impl FnMut(&mut Item), depth: usize) {
    for o in &mut st.objects {
        f(&mut Arc::make_mut(o).item);
    }
    if depth >= MAX_DEPTH {
        return;
    }
    for t in st.tables.values_mut() {
        for c in &mut Arc::make_mut(t).cells {
            story_items_mut(&mut c.text, f, depth + 1);
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        story_items_mut(&mut Arc::make_mut(n).text, f, depth + 1);
    }
}

/// The parents the pages `pages` of `src` use, and the parents those are based on; a parent `d`
/// has one of the same name for brings none of its bases.
fn needed_parents(d: &Document, src: &Document, pages: &[usize]) -> BTreeSet<SpreadId> {
    let mut todo: Vec<SpreadId> = pages.iter().filter_map(|&abs| src.page(abs).and_then(|pg| pg.parent)).collect();
    let mut needed: BTreeSet<SpreadId> = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if !needed.insert(id) {
            continue;
        }
        let Some(sp) = src.parent_index(id).and_then(|i| src.parents.get(i)) else { continue };
        if same_parent(&d.parents, sp).is_some() {
            continue;
        }
        todo.extend(bases_of(sp));
    }
    needed
}

/// The parents `sp` is based on and the ones its pages use.
fn bases_of(sp: &designcraft_doc::Spread) -> impl Iterator<Item = SpreadId> + '_ {
    sp.parent.as_ref().and_then(|info| info.based_on).into_iter().chain(sp.pages.iter().filter_map(|pg| pg.parent))
}

/// The parent among `parents` labelled as parent `sp` of another document is.
fn same_parent<'a>(parents: &'a [Arc<designcraft_doc::Spread>], sp: &designcraft_doc::Spread) -> Option<&'a Arc<designcraft_doc::Spread>> {
    let label = sp.parent.as_ref()?.label();
    parents.iter().find(|p| p.parent.as_ref().is_some_and(|i| i.label() == label))
}

/// A parent prefix that `d` has no parent for and none of the `avoid` has: A, B, C…, then P1, P2….
fn free_prefix(d: &Document, avoid: &HashSet<String>) -> String {
    let free = |s: &str| !avoid.contains(s) && !d.parents.iter().any(|p| p.parent.as_ref().is_some_and(|i| i.prefix == s));
    ('A'..='Z').map(|c| c.to_string()).chain((d.parents.len() + 1..).map(|n| format!("P{n}"))).find(|s| free(s)).unwrap_or_default()
}

/// The parents of `src` that pages `pages` need and `d` has none of the same name for.
fn parents_to_copy(d: &Document, src: &Document, pages: &[usize]) -> Vec<SpreadId> {
    let needed = needed_parents(d, src, pages);
    src.parents.iter().filter(|sp| needed.contains(&sp.id) && sp.parent.is_some() && same_parent(&d.parents, sp).is_none()).map(|sp| sp.id).collect()
}

/// Match the objects of parent `sp` to the ones of the same kind in the same place on `same` (its
/// namesake), so local overrides keep hiding theirs.
fn map_parent_items(sp: &designcraft_doc::Spread, same: &designcraft_doc::Spread, items: &mut HashMap<ItemId, ItemId>) {
    let mut free: Vec<&Arc<Item>> = same.items.iter().collect();
    for it in &sp.items {
        let (b, kind) = (it.bounds(), std::mem::discriminant(&it.content));
        let near = |m: &&Arc<Item>| {
            let c = m.bounds();
            std::mem::discriminant(&m.content) == kind
                && [(c.x0, b.x0), (c.y0, b.y0), (c.x1, b.x1), (c.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() < 0.5)
        };
        if let Some(k) = free.iter().position(near) {
            items.insert(it.id, free.remove(k).id);
        }
    }
}

/// Give `d` the parents the pages `pages` of `src` use, and the parents those are based on: the
/// parent of the same name in `d`, or a copy (with its objects) under a free prefix. Returns the
/// parent each of `src` is in `d`, and the copy of each copied parent object.
type Adopted = (HashMap<SpreadId, SpreadId>, HashMap<ItemId, ItemId>, HashMap<StoryId, StoryId>);

fn adopt_parents(d: &mut Document, src: &Document, pages: &[usize], op: &mut CopiedFieldNames) -> Result<Adopted> {
    let needed = needed_parents(d, src, pages);
    let mut stories = HashMap::new();
    let mut map = HashMap::new();
    let mut copied = Vec::new();
    let mut items = HashMap::new();
    // Parents match the ones `d` had before, not the copies made here, and a new prefix is none a
    // parent of `src` that is needed has.
    let before = d.parents.clone();
    let needed_prefixes: HashSet<String> =
        src.parents.iter().filter(|sp| needed.contains(&sp.id)).filter_map(|sp| sp.parent.as_ref().map(|i| i.prefix.clone())).collect();
    for sp in src.parents.iter().filter(|sp| needed.contains(&sp.id)) {
        let Some(info) = &sp.parent else { continue };
        if let Some(same) = same_parent(&before, sp) {
            map.insert(sp.id, same.id);
            map_parent_items(sp, same, &mut items);
            continue;
        }
        let mut copy = designcraft_doc::Spread::clone(sp);
        copy.items.clear();
        copy.id = SpreadId(d.alloc());
        for pg in &mut copy.pages {
            pg.id = PageId(d.alloc());
        }
        let taken = d.parents.iter().any(|p| p.parent.as_ref().is_some_and(|i| i.prefix == info.prefix));
        let prefix = if taken { free_prefix(d, &needed_prefixes) } else { info.prefix.clone() };
        if let Some(i) = copy.parent.as_mut() {
            i.prefix = prefix;
        }
        map.insert(sp.id, copy.id);
        copied.push((sp.id, d.parents.len()));
        d.parents.push(Arc::new(copy));
    }
    // The bases of a parent `d` has are not copied, but an override of their objects still hides
    // the ones of their namesakes.
    let mut seen = needed.clone();
    let mut todo: Vec<SpreadId> =
        src.parents.iter().filter(|sp| needed.contains(&sp.id) && same_parent(&before, sp).is_some()).flat_map(|sp| bases_of(sp)).collect();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(sp) = src.parent_index(id).and_then(|i| src.parents.get(i)) else { continue };
        if let Some(same) = same_parent(&before, sp) {
            map_parent_items(sp, same, &mut items);
            todo.extend(bases_of(sp));
        }
    }
    // Bases and parent pages follow the map; overrides of a base that isn't copied are dropped.
    for &(from, at) in &copied {
        let Some(sp) = src.parent_index(from).and_then(|i| src.parents.get(i)) else { continue };
        let ids: Vec<ItemId> = sp.items.iter().map(|it| it.id).collect();
        let entries: Vec<_> = ids.iter().map(|&id| (id, SpreadRef::Parent(at), Vec2::ZERO)).collect();
        let (new, copied_stories) = crate::cmd::object::duplicate_from_other_with_story_map(d, src, &entries, op)?;
        items.extend(ids.into_iter().zip(new));
        stories.extend(copied_stories);
    }
    for &(_, at) in &copied {
        let Some(sp) = d.parents.get_mut(at) else { continue };
        let sp = Arc::make_mut(sp);
        if let Some(info) = sp.parent.as_mut() {
            info.based_on = info.based_on.and_then(|b| map.get(&b).copied());
        }
        for pg in &mut sp.pages {
            pg.parent = pg.parent.and_then(|b| map.get(&b).copied());
            pg.overridden = pg.overridden.iter().filter_map(|i| items.get(i).copied()).collect();
        }
        for it in &mut sp.items {
            walk_mut(Arc::make_mut(it), &mut |i| i.overrides = i.overrides.and_then(|o| items.get(&o).copied()), 0);
        }
    }
    Ok((map, items, stories))
}

/// The styles the objects `roots` of `d` (copied from `src`) use, with their text, tables and
/// anchored objects: the ones `d` has no style of that name for come from `src`, with the styles
/// they are based on or name and the swatches those use. Returns a sentence for each shortcut of an
/// incoming cell or table style that was not kept.
fn adopt_styles(d: &mut Document, src: &Document, roots: &[ItemId]) -> Result<Vec<String>> {
    let mut used = UsedStyles::default();
    let mut stories: Vec<StoryId> = Vec::new();
    for id in roots {
        if let Some(it) = d.item(*id) {
            used.item(it, &mut stories);
        }
    }
    let mut seen: HashSet<StoryId> = HashSet::new();
    while let Some(sid) = stories.pop() {
        if !seen.insert(sid) {
            continue;
        }
        if let Some(st) = d.story(sid) {
            used.story(st, &mut stories, 0);
        }
    }
    let (theirs, mine) = (&src.styles, d.styles.clone());
    let mut styles = (*mine).clone();
    // Object styles, then table and cell styles, with their bases; the paragraph styles they name
    // join the text's.
    let mut todo: Vec<String> = used.object.drain().collect();
    let mut done = HashSet::new();
    while let Some(name) = todo.pop() {
        if !done.insert(name.clone()) || styles.object_style(&name).is_some() {
            continue;
        }
        let Some(o) = theirs.object_style(&name) else { continue };
        todo.extend(o.based_on.iter().cloned());
        used.paragraph.extend(o.paragraph_style.iter().cloned());
        styles.object.push(o.clone());
    }
    // The table and cell styles that come in, which keep their shortcuts only where no style here holds the chord.
    let mut claiming = Vec::new();
    let mut todo: Vec<String> = used.table.drain().collect();
    while let Some(name) = todo.pop() {
        if styles.table.iter().any(|t| t.name == name) {
            continue;
        }
        let Some(t) = theirs.table.iter().find(|t| t.name == name) else { continue };
        todo.extend(t.based_on.iter().cloned());
        used.cell.extend([&t.header, &t.body, &t.footer, &t.left_column, &t.right_column].into_iter().flatten().cloned());
        claiming.push((StyleKind::Table, t.name.clone()));
        styles.table.push(t.clone());
    }
    let mut todo: Vec<String> = used.cell.drain().collect();
    while let Some(name) = todo.pop() {
        if styles.cell.iter().any(|c| c.name == name) {
            continue;
        }
        let Some(c) = theirs.cell.iter().find(|c| c.name == name) else { continue };
        todo.extend(c.based_on.iter().cloned());
        used.paragraph.extend(c.paragraph_style.iter().cloned());
        claiming.push((StyleKind::Cell, c.name.clone()));
        styles.cell.push(c.clone());
    }
    let dropped = crate::cmd::style::drop_taken_shortcuts(&mut styles, &claiming);
    if styles != *mine {
        *d.styles_mut() = styles;
    }
    let paragraph: Vec<String> = used.paragraph.into_iter().collect();
    let character: Vec<String> = used.character.into_iter().collect();
    crate::cmd::load_styles::adopt_used(d, src, &paragraph, &character, &[], &[], COPY)?;
    d.adopt_style_swatches(src, &mine);
    // The conditions of the text, and of the paragraph and character styles that came with it.
    let mut conditions = used.conditions;
    let new_paragraph = d.styles.paragraph.iter().filter(|s| mine.para(&s.name).is_none());
    let new_character = d.styles.character.iter().filter(|s| mine.char_style(&s.name).is_none());
    conditions.extend(new_paragraph.flat_map(|s| s.chars.conditions.iter().flatten().cloned()));
    conditions.extend(new_character.flat_map(|s| s.chars.conditions.iter().flatten().cloned()));
    adopt_conditions(d, src, &conditions);
    Ok(dropped)
}

/// The conditions `names` that `src` defines and `d` does not, with their visibility: text under
/// them stays hidden where it is hidden in `src`.
fn adopt_conditions(d: &mut Document, src: &Document, names: &BTreeSet<String>) {
    for c in &src.conditions {
        if names.contains(&c.name) && !d.conditions.iter().any(|x| x.name == c.name) {
            d.conditions.push(c.clone());
        }
    }
}

/// Names of the styles copied objects use.
#[derive(Default)]
struct UsedStyles {
    paragraph: BTreeSet<String>,
    character: BTreeSet<String>,
    object: HashSet<String>,
    table: HashSet<String>,
    cell: HashSet<String>,
    conditions: BTreeSet<String>,
}

/// How deep into tables in cells and notes [`UsedStyles::story`] goes.
const MAX_DEPTH: usize = 64;

impl UsedStyles {
    /// `it` and its members; the stories of its text frames go to `stories`.
    fn item(&mut self, it: &Item, stories: &mut Vec<StoryId>) {
        it.walk(&mut |i| {
            if !i.object_style.is_empty() {
                self.object.insert(i.object_style.clone());
            }
            if let Content::Text(tf) = &i.content {
                stories.push(tf.story);
            }
        });
    }

    /// The text of `st`, its tables and notes, and its anchored objects.
    fn story(&mut self, st: &Story, stories: &mut Vec<StoryId>, depth: usize) {
        self.paragraph.extend(st.paras.iter().map(|p| p.style.clone()));
        self.character.extend(st.chars.iter().map(|c| c.format.style.clone()));
        self.conditions.extend(st.chars.iter().flat_map(|c| c.format.over.conditions.iter().flatten().cloned()));
        self.conditions.extend(st.paras.iter().flat_map(|p| p.chars.conditions.iter().flatten().cloned()));
        // The character styles a paragraph's own settings name.
        self.character.extend(st.paras.iter().flat_map(|p| crate::cmd::load_styles::para_char_styles(&p.para)).cloned());
        for o in &st.objects {
            self.item(&o.item, stories);
        }
        if depth >= MAX_DEPTH {
            return;
        }
        for t in st.tables.values() {
            if !t.style.is_empty() {
                self.table.insert(t.style.clone());
            }
            for c in &t.cells {
                if !c.style.is_empty() {
                    self.cell.insert(c.style.clone());
                }
                self.story(&c.text, stories, depth + 1);
            }
        }
        for n in st.notes.iter().chain(&st.endnotes) {
            self.story(&n.text, stories, depth + 1);
        }
    }
}

#[cfg(test)]
#[path = "other_document_tests.rs"]
mod tests;
