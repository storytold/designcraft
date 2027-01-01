//! The walk of the rules that look at objects: everything the pages and parent pages hold, the
//! objects anchored in their text and the graphics of their table cells included.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use designcraft_compose::{Cache, FrameText};
use designcraft_doc::{AnchoredObject, Content, Document, Graphic, Item, ItemId, SpreadRef, StoryId};
use designcraft_geom::Affine;

use super::page_of;

/// What [`walk_objects`] comes by.
pub(super) enum Object<'a> {
    Item(&'a Item),
    /// The graphic of a table cell, shown by the text frame `frame`.
    Cell {
        frame: ItemId,
        graphic: &'a Graphic,
    },
}

/// An object where it is drawn.
pub(super) struct Placed<'a> {
    pub object: Object<'a>,
    pub spread: SpreadRef,
    /// From the space the object is in to the spread's: that of its group or frame, or of the line
    /// or cell of text that holds it.
    pub parent: Affine,
    /// The page it is on: for one in text, the page of the frame on the spread. None on a parent
    /// page.
    pub page: Option<usize>,
    /// The group or frame it is in, or the text frame that shows the text it is in.
    pub within: Option<ItemId>,
    /// It is in text, or in something that is.
    pub in_text: bool,
}

enum Node {
    Item(Arc<Item>),
    Anchored(Arc<AnchoredObject>),
}

struct Step {
    node: Node,
    parent: Affine,
    /// The page, once an object in text has one; `Some(None)` on a parent page.
    page: Option<Option<usize>>,
    within: Option<ItemId>,
}

/// Every object of the spreads, then of the parent spreads, in drawing order; a group, a frame or
/// a text frame comes before what it holds. Objects in text no frame shows (overset, hidden or
/// deleted) are left out, and one that is shown again (a repeated header row) comes once.
pub(super) fn walk_objects(d: &Document, cache: &Cache, f: &mut dyn FnMut(&Placed)) {
    let mut seen = HashSet::new();
    // By the frame's story too: copies of a story (data merge) keep the ids of its tables.
    let mut cells = HashSet::new();
    // Asking the cache reads every spread, and a story can run through hundreds of frames.
    let mut composed = HashMap::new();
    let document = d.spreads.iter().enumerate().map(|(i, sp)| (SpreadRef::Doc(i), sp));
    for (spread, sp) in document.chain(d.parents.iter().enumerate().map(|(i, sp)| (SpreadRef::Parent(i), sp))) {
        let top = |it: &Arc<Item>| Step { node: Node::Item(it.clone()), parent: Affine::IDENTITY, page: None, within: None };
        let mut pending: Vec<Step> = sp.items.iter().rev().map(top).collect();
        while let Some(Step { node, parent, page: in_text, within }) = pending.pop() {
            let it = match &node {
                Node::Item(it) => it.as_ref(),
                Node::Anchored(o) => &o.item,
            };
            // This also stops an object that would contain its own frame.
            if in_text.is_some() && !seen.insert(it.id) {
                continue;
            }
            let page = in_text.unwrap_or_else(|| page_of(d, spread, it, parent));
            f(&Placed { object: Object::Item(it), spread, parent, page, within, in_text: in_text.is_some() });
            let inside = |c: &Arc<Item>| Step { node: Node::Item(c.clone()), parent: parent * it.xf, page: in_text, within: Some(it.id) };
            pending.extend(it.children().iter().rev().map(inside));
            let Content::Text(tf) = &it.content else { continue };
            let cs = composed.entry(tf.story).or_insert_with(|| cache.get(d, tf.story, None));
            let Some(text) = cs.frame(it.id) else { continue };
            let mut held = Vec::new();
            for (story, ft, xf) in texts(cs.story, text, parent * d.text_xf(it)) {
                let anchored = ft.objects.iter().map(|o| (o.object.clone(), xf * Affine::translate(o.origin.to_vec2())));
                held.extend(anchored.map(|(o, parent)| Step { node: Node::Anchored(o), parent, page: Some(page), within: Some(it.id) }));
                for (table, cell) in ft.tables.iter().flat_map(|t| t.cells.iter().map(|c| (t.table, c))) {
                    if let Some(graphic) = cell.graphic.as_ref().filter(|_| cells.insert((tf.story, story, table, cell.row, cell.col))) {
                        let object = Object::Cell { frame: it.id, graphic };
                        let parent = xf * Affine::translate(cell.clip.origin().to_vec2());
                        f(&Placed { object, spread, parent, page, within: Some(it.id), in_text: true });
                    }
                }
            }
            pending.extend(held.into_iter().rev());
        }
    }
}

/// Object `id` and what holds it, from the inside out, up to the first that is on a spread itself: the text frame that
/// shows an anchored object, and between the two the groups and anchored frames it is in. Only `id` when no spread
/// shows it.
pub fn holders(d: &Document, cache: &Cache, id: ItemId) -> Vec<ItemId> {
    let mut out = vec![id];
    if d.find(id).is_some() {
        return out;
    }
    let mut within = HashMap::new();
    walk_objects(d, cache, &mut |placed| {
        if let Object::Item(it) = placed.object {
            within.entry(it.id).or_insert(placed.within);
        }
    });
    // A holder is walked before what it holds, so this comes to an end.
    let mut at = id;
    while let Some(holder) = within.get(&at).copied().flatten() {
        out.push(holder);
        if d.find(holder).is_some() {
            break;
        }
        at = holder;
    }
    out
}

/// `frame` and the text of the notes and table cells in it, at any depth, each with its story and
/// the transform from its space to the one `xf` takes the frame's text to.
fn texts(story: StoryId, frame: &FrameText, xf: Affine) -> Vec<(StoryId, &FrameText, Affine)> {
    let mut out = Vec::new();
    let mut pending = vec![(story, frame, xf)];
    while let Some((story, ft, xf)) = pending.pop() {
        out.push((story, ft, xf));
        let notes = ft.notes.iter().filter_map(|n| Some((n.text.story, n.text.frames.first()?, xf * Affine::translate(n.origin.to_vec2()))));
        let cells = ft.tables.iter().flat_map(|t| &t.cells).filter_map(|c| Some((c.text.story, c.text.frames.first()?, xf * c.text_xf())));
        pending.extend(notes.chain(cells));
    }
    out
}
