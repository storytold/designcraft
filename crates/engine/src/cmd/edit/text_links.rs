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

/// A copied slice put into a story's own text.
pub(crate) struct Edit {
    /// The text that was deleted for it, and where that made the story part two tables with a
    /// return ([`Story::delete_with_returns`]).
    pub(crate) replaced: Range<usize>,
    pub(crate) deleted: Vec<usize>,
    /// Where the slice went in, its length, and where a return went in with it
    /// ([`Story::insert_story_with_returns`]).
    pub(crate) at: usize,
    pub(crate) len: usize,
    pub(crate) returns: Vec<usize>,
}

/// The links of a story that an [`Edit`] met.
#[derive(Default)]
pub(crate) struct Met {
    /// A link had text on both sides of the edit, or on one side of it and all the text it
    /// replaced: the new text belongs to that link, as typed text does.
    inside: bool,
    /// The links whose text the edit replaced from some letter to their end, with text past it, or
    /// from their first letter to their last.
    replaced: Vec<u64>,
}

/// Move the links and other text ranges of `story` along with `edit`. They are looked at first: once
/// moved, a link the edit cut looks like one around the new text.
pub(crate) fn follow(d: &mut Document, story: StoryId, edit: &Edit) -> Met {
    let Edit { at, len, .. } = *edit;
    let mut r = edit.replaced.clone();
    // A paste next to a table's caption goes past it, and is not where the text was.
    let in_place = at == r.start && edit.deleted.iter().all(|&x| x >= at);
    if !in_place {
        d.adjust_text_ranges(story, r, 0);
        d.adjust_text_ranges_for_returns(story, &edit.deleted);
        r = at..at;
    }
    let mut met = Met::default();
    for h in &d.hyperlinks {
        let Some(link) = text_of(h, story) else { continue };
        if link.start <= r.start && r.end <= link.end && link != r && (link.start < r.start || !r.is_empty()) && (r.end < link.end || !r.is_empty()) {
            met.inside = true;
        } else if !r.is_empty() && link.start <= r.start && r.start < link.end {
            met.replaced.push(h.id);
        }
    }
    d.adjust_text_ranges(story, r, len);
    if in_place {
        let deleted: Vec<usize> = edit.deleted.iter().map(|x| x + len).collect();
        d.adjust_text_ranges_for_returns(story, &deleted);
    }
    d.adjust_text_ranges_for_returns(story, &edit.returns);
    met
}

/// The text of `story` that `h` is on.
fn text_of(h: &Hyperlink, story: StoryId) -> Option<Range<usize>> {
    match h.source {
        HyperlinkSource::Text { story: on, start, end } if on == story => Some(start..end),
        _ => None,
    }
}

/// Where a copied slice went into a story's own text, for the links to go with it.
pub(crate) struct Placed<'a> {
    pub(crate) slice: &'a Story,
    pub(crate) story: StoryId,
    pub(crate) edit: Edit,
    pub(crate) met: Met,
    /// How far into `slice` the copied text starts: a paragraph can come before it.
    pub(crate) lead: usize,
    /// The tables that became text before that ([`super::slice_for_story`]).
    pub(crate) tables: &'a [(usize, usize)],
}

impl Placed<'_> {
    /// Where the copied text `r` is in the story now; `None` when nothing is left of it.
    fn place(&self, r: Range<usize>) -> Option<Range<usize>> {
        let anchor = TABLE_ANCHOR.len_utf8();
        let as_text = |(s, e), &(a, len): &(usize, usize)| Document::remap_range(a..a + anchor, len, s, e);
        let (start, end) = self.tables.iter().try_fold((r.start, r.end), as_text)?;
        let to = self.edit.at + self.lead;
        let (start, end) = (to + start, to + end);
        let returns = &self.edit.returns;
        Some(start + returns.partition_point(|&r| r <= start)..end + returns.partition_point(|&r| r < end))
    }
}

/// Give the text that was pasted and the objects anchored in it copies of the hyperlinks the
/// originals have in `src`. `placed`: where the text went, unless into a table cell or a footnote,
/// whose text can't have links. Text has one link at most, as a file can hold: where a link covers
/// the text the paste replaced and more, or the caret, the pasted text belongs to that link, as
/// typed text does. Text with links of its own doesn't join a link it replaced whole or whose end
/// it replaced along with text past it: that link keeps what is left of it.
pub(crate) fn paste(d: &mut Document, src: &Document, adopted: &Adopted, placed: Option<Placed>, from: CopyFrom) {
    let mut anchors = copied_anchors(d, src, &adopted.stories);
    let Some(p) = placed else { return copy_hyperlinks(d, src, &adopted.items, &adopted.stories, &anchors, from) };
    let at = p.edit.at;
    if let Some(st) = d.story(p.story) {
        let before = st.text.get(..at).map_or(0, |t| t.matches(designcraft_doc::ANCHOR_MARK).count());
        anchors.extend(p.slice.anchors.iter().zip(st.anchors.iter().skip(before)).map(|(old, new)| (old.id, new.id)));
    }
    let mut stories = adopted.stories.clone();
    stories.insert(p.slice.id, p.story);
    let first = d.hyperlinks.len();
    copy_hyperlinks(d, src, &adopted.items, &stories, &anchors, from);
    let mut copies = d.hyperlinks.split_off(first);
    let mut linked = false;
    copies.retain_mut(|h| {
        let Some(r) = text_of(h, p.story) else { return true };
        let Some(Range { start, end }) = p.place(r).filter(|_| !p.met.inside) else { return false };
        h.source = HyperlinkSource::Text { story: p.story, start, end };
        linked = true;
        true
    });
    if linked {
        d.hyperlinks.retain_mut(|h| match &mut h.source {
            HyperlinkSource::Text { start, end, .. } if p.met.replaced.contains(&h.id) => {
                *end = at.min(*end);
                *start < *end
            }
            _ => true,
        });
    }
    d.hyperlinks.extend(copies);
}
