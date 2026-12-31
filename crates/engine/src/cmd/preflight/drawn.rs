//! What a PDF export of the whole document draws, for the rules about what prints. An object is
//! drawn where the export's own tests say so (`designcraft_pdf`): on a visible, printable layer,
//! neither hidden nor nonprinting itself or through a group, in the active state of a multi-state
//! object, on a page that shows its parent page, or in a frame that shows the text it is anchored in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::{AnchoredObject, Content, Document, Item, SpreadRef};
use designcraft_geom::Affine;
use designcraft_pdf::{drawn_children, item_exported, layer_exported, shown_parent_items};

use super::page_of;

/// A page item to look at: a spread's or a parent page's (or inside one), or an anchored object.
enum Node {
    Item(Arc<Item>),
    Anchored(Arc<AnchoredObject>),
}

impl Node {
    fn item(&self) -> &Item {
        match self {
            Node::Item(it) => it,
            Node::Anchored(o) => &o.item,
        }
    }
}

/// Where an object is drawn.
#[derive(Clone, Copy)]
pub(super) struct Place {
    /// The page it sits on; of a parent page's object the first page that shows it, of an anchored
    /// one the page of the frame that holds it.
    pub page: Option<usize>,
    /// It is on a parent page, or anchored in text there.
    pub on_parent: bool,
    /// The spread it is on, but for objects of parent pages and anchored ones.
    pub spread: Option<usize>,
    /// The spread `parent` takes it to: also of a parent page's object, but not of an anchored one.
    pub sheet: Option<usize>,
    /// What it is in, to the spread. Of an anchored object only the scale and the turn are right.
    pub parent: Affine,
    /// The page its text is composed for (a parent page's text, per page).
    pub composed: Option<usize>,
}

/// Every object the export draws, once, in drawing order: a parent page's on the first page that
/// shows it.
pub(super) fn walk(d: &Document, cache: &Cache, f: &mut dyn FnMut(&Item, &Place)) {
    walk_where(d, cache, &|_, _| true, f);
}

/// [`walk`] over the objects that are `there` where they are shown: a parent page's comes on the first
/// page where it is, as pages of one parent can differ in size. What is in an object that is not is
/// asked for by itself.
pub(super) fn walk_where(d: &Document, cache: &Cache, there: &dyn Fn(&Item, &Place) -> bool, f: &mut dyn FnMut(&Item, &Place)) {
    // This also stops an anchored object that would contain its own frame.
    let mut seen = HashSet::new();
    // Each story is asked of the cache once, not per frame: a lookup reads every frame of the
    // story, which over a book's frames grows with the square of its length.
    let mut composed_stories = HashMap::new();
    for (si, sp) in d.spreads.iter().enumerate() {
        let first = d.first_page_of_spread(si);
        let mut stack: Vec<(Node, Place)> = Vec::new();
        for pi in (0..sp.pages.len()).rev() {
            let page = Some(first + pi);
            let shown = shown_parent_items(d, si, pi).into_iter().rev();
            stack.extend(shown.map(|(parent, it)| {
                (Node::Item(it.clone()), Place { page, on_parent: true, spread: None, sheet: Some(si), parent, composed: page })
            }));
        }
        let own = Place { page: None, on_parent: false, spread: Some(si), sheet: Some(si), parent: Affine::IDENTITY, composed: None };
        let exported = sp.items.iter().rev().filter(|it| d.layer(it.layer).is_some_and(layer_exported));
        stack.extend(exported.map(|it| (Node::Item(it.clone()), own)));
        while let Some((node, mut place)) = stack.pop() {
            let it = node.item();
            if !item_exported(it) {
                continue;
            }
            if seen.contains(&it.id) {
                // A group that was there on an earlier page can hold an object that comes with this one.
                if place.sheet.is_some() {
                    let inside = Place { parent: place.parent * it.xf, ..place };
                    let children: Vec<_> = drawn_children(it).map(|c| (Node::Item(c.clone()), inside)).collect();
                    stack.extend(children.into_iter().rev());
                }
                continue;
            }
            if place.spread.is_some() {
                place.page = page_of(d, SpreadRef::Doc(si), it, place.parent);
            }
            if there(it, &place) {
                seen.insert(it.id);
                f(it, &place);
            }
            let inside = Place { parent: place.parent * it.xf, ..place };
            let children: Vec<_> = drawn_children(it).map(|c| (Node::Item(c.clone()), inside)).collect();
            if let Content::Text(tf) = &it.content {
                let cs = composed_stories.entry((tf.story, place.composed)).or_insert_with(|| cache.get(d, tf.story, place.composed));
                let anchored = Place { spread: None, sheet: None, parent: inside.parent * d.text_local(it), ..place };
                // The frame's anchored objects, and those in its footnotes and table cells.
                let mut pending: Vec<_> = cs.frame(it.id).into_iter().collect();
                while let Some(frame) = pending.pop() {
                    stack.extend(frame.objects.iter().map(|o| (Node::Anchored(o.object.clone()), anchored)));
                    pending.extend(frame.notes.iter().filter_map(|n| n.text.frames.first()));
                    pending.extend(frame.tables.iter().flat_map(|t| &t.cells).filter_map(|c| c.text.frames.first()));
                }
            }
            stack.extend(children.into_iter().rev());
        }
    }
}

/// Whether the export draws the fill and stroke of `it` itself: a group draws its objects only.
pub(super) fn paints_itself(it: &Item) -> bool {
    it.children().is_empty() || it.has_nested_items()
}
