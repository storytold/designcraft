//! Cross-reference resolution: the page each text anchor lands on (from composition) and the
//! generated text of each cross-reference.

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_doc::numbering::NumberStarts;
use designcraft_doc::{Document, Story, StoryId, XREF_MARK, xref};

use crate::ComposedStory;

/// Page name of every text anchor in the document.
#[derive(Debug, Default)]
pub struct XrefIndex {
    pages: HashMap<u64, (usize, String)>,
}

pub fn has_xrefs(st: &Story) -> bool {
    !st.xrefs.is_empty()
}

/// The destinations of every cross-reference in `st`: in its text, its footnotes and endnotes and
/// its table cells (those of tables in cells included), in that order.
pub(crate) fn targets(st: &Story, out: &mut Vec<u64>) {
    out.extend(st.xrefs.iter().map(|x| x.target));
    for n in st.notes.iter().chain(&st.endnotes) {
        targets(&n.text, out);
    }
    for t in st.tables.values() {
        for c in &t.cells {
            targets(&c.text, out);
        }
    }
}

impl XrefIndex {
    /// `get` composes a story (normally through the cache). Stories that hold cross-references or
    /// running headers are composed here, not through `get`: through the cache they would build
    /// this index again, directly or by way of the running-header index. Their cross-references
    /// stay unresolved (their anchors' pages hardly move), but their running headers show what
    /// they show on the page, since a long one can push an anchor onto the next page. Those come
    /// from a running-header index of its own, built once, in which the stories that hold
    /// cross-references, sit in anchored frames, or are wrapped by a story in an anchored frame, are composed outside the cache too, so
    /// nothing comes back here.
    pub fn build(doc: &Document, get: &dyn Fn(StoryId) -> Arc<ComposedStory>) -> XrefIndex {
        Self::build_with(doc, get, &|_| None)
    }

    /// [`XrefIndex::build`] where `plain` may give a story's composition without an index (what
    /// `compose_story` with default options makes of it) from a cache, instead of composing it here.
    pub fn build_with(
        doc: &Document,
        get: &dyn Fn(StoryId) -> Arc<ComposedStory>,
        plain: &dyn Fn(StoryId) -> Option<Arc<ComposedStory>>,
    ) -> XrefIndex {
        let mut pages = HashMap::new();
        let mut running: Option<Arc<crate::vars::RunningIndex>> = None;
        let anchored = |st: &Story| st.frames.iter().any(|f| doc.find(*f).is_none());
        for (sid, st) in &doc.stories {
            if st.anchors.is_empty() {
                continue;
            }
            let with_running = crate::vars::has_running(doc, st);
            let cs = if let Some(cs) = (!with_running && has_xrefs(st)).then(|| plain(*sid)).flatten() {
                cs
            } else if has_xrefs(st) || with_running {
                let running = with_running.then(|| {
                    running
                        .get_or_insert_with(|| {
                            Arc::new(crate::vars::RunningIndex::build(doc, &|s| match doc.stories.get(&s) {
                                // An anchored frame's story (itself or a wrap neighbour) would compose its host through the cache too.
                                Some(src)
                                    if has_xrefs(src)
                                        || anchored(src)
                                        || crate::wrap::neighbours(doc, s).iter().any(|n| doc.stories.get(n).is_some_and(|ns| anchored(ns))) =>
                                {
                                    Arc::new(crate::compose_story(doc, s, &Default::default()))
                                }
                                _ => get(s),
                            }))
                        })
                        .clone()
                });
                Arc::new(crate::compose_story(doc, *sid, &crate::ComposeOptions { running, ..Default::default() }))
            } else {
                get(*sid)
            };
            for a in &st.anchors {
                let Some(pos) = st.anchor_pos(a.id) else { continue };
                if let Some((page, ..)) = crate::vars::place(doc, &cs, pos) {
                    pages.insert(a.id, (page, doc.page_name(page)));
                }
            }
        }
        XrefIndex { pages }
    }

    /// Page name of an anchor.
    pub fn page(&self, anchor: u64) -> Option<&str> {
        self.pages.get(&anchor).map(|p| p.1.as_str())
    }

    /// Absolute page index of an anchor.
    pub fn page_index(&self, anchor: u64) -> Option<usize> {
        self.pages.get(&anchor).map(|p| p.0)
    }
}

/// The text a cross-reference shows ("??" when its destination is gone, like an unresolved
/// reference in typesetting, unless the text was edited).
pub fn xref_text(doc: &Document, x: &xref::CrossRef, index: Option<&XrefIndex>) -> String {
    let cell = std::cell::OnceCell::new();
    xref_text_with(doc, x, index, &|| cell.get_or_init(|| doc.number_starts()))
}

/// [`xref_text`] with `starts`, the document's numbering starts, asked for only when a
/// destination's number needs them (composition builds them once for all the references it shows).
pub(crate) fn xref_text_with<'s>(doc: &Document, x: &xref::CrossRef, index: Option<&XrefIndex>, starts: &dyn Fn() -> &'s NumberStarts) -> String {
    // Edited text stays as typed; its page numbers still follow the destination, or show the
    // page last shown when the destination is gone (as in InDesign).
    if let Some(t) = &x.text {
        let live = index.filter(|_| doc.xref_values_with(x.target, starts).is_some()).and_then(|i| i.page(x.target));
        return xref::expand_edited(t, live.or(x.page.as_deref()).unwrap_or("?"));
    }
    let Some(mut v) = doc.xref_values_with(x.target, starts) else { return "??".into() };
    v.page = index.and_then(|i| i.page(x.target)).unwrap_or("?").to_string();
    let def = doc.xref_format(&x.format).map_or("<fullPara />", |f| f.definition.as_str());
    xref::expand(def, &v)
}

/// Generated text of the cross-references in `range` of `story`, by byte of their mark.
pub fn texts_in(doc: &Document, story: &Story, range: std::ops::Range<usize>, index: Option<&XrefIndex>) -> HashMap<usize, String> {
    if story.xrefs.is_empty() {
        return HashMap::new();
    }
    let before = story.text[..range.start].matches(XREF_MARK).count();
    let cell = std::cell::OnceCell::new();
    texts_after(doc, story, range, before, index, &|| cell.get_or_init(|| doc.number_starts()))
}

/// [`texts_in`] for a caller that already knows `before`, the number of cross-reference marks in
/// `story` before `range`.
pub(crate) fn texts_after<'s>(
    doc: &Document,
    story: &Story,
    range: std::ops::Range<usize>,
    before: usize,
    index: Option<&XrefIndex>,
    starts: &dyn Fn() -> &'s NumberStarts,
) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    if story.xrefs.is_empty() {
        return out;
    }
    for (k, (i, _)) in story.text[range.clone()].match_indices(XREF_MARK).enumerate() {
        if let Some(x) = story.xrefs.get(before + k) {
            out.insert(range.start + i, xref_text_with(doc, x, index, starts));
        }
    }
    out
}
