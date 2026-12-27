//! The hyperlinks of copied text. They are kept on the document, not in the story, so a copy takes
//! along those on the text it copies, and a paste gives the pasted text links of its own.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use designcraft_doc::{Document, Hyperlink, HyperlinkSource, ItemId, Story, StoryId, Styles, TABLE_ANCHOR};

use crate::Session;
use crate::cmd::object::{CopyFrom, copied_anchors, copy_hyperlinks, retarget_copied_xrefs};

/// Where the copied text `slice` comes from, for the document Paste is in ([`CopyFrom`]).
pub(crate) fn copied_from(s: &Session, slice: &Arc<Story>) -> CopyFrom {
    let here = s.active().map(|st| (st.uid, st.identity_epoch));
    let source = s.text_copy_origin.as_ref().filter(|(copy, _)| std::ptr::eq(copy.as_ptr(), Arc::as_ptr(slice))).map(|(_, source)| *source);
    if source == here { CopyFrom::SameDocument } else { CopyFrom::OtherDocument }
}

/// The links on the text in `range` of `story`, cut to it, as links on `slice`, the text copied
/// from there.
pub(crate) fn on_slice(doc: &Document, story: StoryId, range: &Range<usize>, slice: &Story) -> Vec<Hyperlink> {
    let on_text = |h: &Hyperlink| {
        let HyperlinkSource::Text { story: on, start, end } = h.source else { return None };
        let (start, end) = (start.max(range.start), end.min(range.end));
        let source = HyperlinkSource::Text { story: slice.id, start: start.checked_sub(range.start)?, end: end.checked_sub(range.start)? };
        (on == story && start < end).then(|| Hyperlink { source, ..h.clone() })
    };
    doc.hyperlinks.iter().filter_map(on_text).collect()
}

/// What pasted text brought along ([`super::adopt_text`]).
#[derive(Default)]
pub(crate) struct Adopted {
    /// The styles of the document it comes from, with their swatches named as here.
    pub(crate) styles: Arc<Styles>,
    /// The copy here of each object anchored in it, and of each story those objects show.
    pub(crate) items: HashMap<ItemId, ItemId>,
    pub(crate) stories: HashMap<StoryId, StoryId>,
}

/// Give the objects anchored in the copied text `slice` ids of their own, and their stories copies
/// from `src` whose cross-references go to the anchors copied with them.
pub(crate) fn adopt(d: &mut Document, slice: &mut Story, src: &Document) -> Adopted {
    let (items, stories) = d.adopt_anchored_from(slice, src);
    retarget_copied_xrefs(d, src, &stories);
    Adopted { items, stories, ..Default::default() }
}

/// Where a copied slice went into a story's own text.
pub(crate) struct Placed<'a> {
    /// The slice as it was inserted, and the text of `story` it became. A return can come with it,
    /// which parts a table from one next to it.
    pub(crate) slice: &'a Story,
    pub(crate) story: StoryId,
    pub(crate) text: Range<usize>,
    /// How far into `slice` the copied text starts: a paragraph can come before it.
    pub(crate) lead: usize,
    /// The tables that became text before that ([`super::slice_for_story`]).
    pub(crate) tables: &'a [(usize, usize)],
}

/// Give the text that was pasted and the objects anchored in it copies of the hyperlinks the
/// originals have in `src`. `placed`: where the text went, unless into a table cell or a footnote,
/// whose text can't have links. Text has one link at most, as a file can hold: where a link covers
/// the pasted text, it belongs to that link, as typed text does.
pub(crate) fn paste(d: &mut Document, src: &Document, adopted: &Adopted, placed: Option<Placed>, from: CopyFrom) {
    let mut anchors = copied_anchors(d, src, &adopted.stories);
    let Some(p) = placed else { return copy_hyperlinks(d, src, &adopted.items, &adopted.stories, &anchors, from) };
    let Placed { slice, text, lead, .. } = p;
    // Where in the slice a return was put that parts two tables.
    let mut returns = Vec::new();
    if let Some(st) = d.story(p.story) {
        let mut now = st.text.get(text.clone()).unwrap_or_default().chars().peekable();
        for (i, c) in slice.text.char_indices() {
            if c != '\n' && now.next_if_eq(&'\n').is_some() {
                returns.push(i);
            }
            now.next();
        }
        let before = st.text.get(..text.start).map_or(0, |t| t.matches(designcraft_doc::ANCHOR_MARK).count());
        anchors.extend(slice.anchors.iter().zip(st.anchors.iter().skip(before)).map(|(old, new)| (old.id, new.id)));
    }
    let mut stories = adopted.stories.clone();
    stories.insert(slice.id, p.story);
    let first = d.hyperlinks.len();
    copy_hyperlinks(d, src, &adopted.items, &stories, &anchors, from);
    let copies = d.hyperlinks.split_off(first);
    let on = |h: &Hyperlink| match h.source {
        HyperlinkSource::Text { story, start, end } if story == p.story => Some(start..end),
        _ => None,
    };
    // A link whose whole text the paste replaced has gone with it when the new text has its own.
    if copies.iter().any(|h| on(h).is_some()) {
        d.hyperlinks.retain(|h| on(h).is_none_or(|r| r != text));
    }
    let inside = d.hyperlinks.iter().filter_map(on).any(|r| r.start <= text.start && text.end <= r.end);
    for mut h in copies {
        if let Some(r) = on(&h) {
            let anchor = TABLE_ANCHOR.len_utf8();
            let moved = p.tables.iter().try_fold((r.start, r.end), |(s, e), &(a, len)| Document::remap_range(a..a + anchor, len, s, e));
            let Some((start, end)) = moved.filter(|_| !inside) else { continue };
            let (start, end) = (start + lead, end + lead);
            let start = start + returns.iter().filter(|&&r| r <= start).count();
            let end = end + returns.iter().filter(|&&r| r < end).count();
            h.source = HyperlinkSource::Text { story: p.story, start: text.start + start, end: text.start + end };
        }
        d.hyperlinks.push(h);
    }
}
