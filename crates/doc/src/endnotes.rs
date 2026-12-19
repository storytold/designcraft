//! Endnotes (Type › Insert Endnote).
//!
//! An endnote reference is an [`ENDNOTE_REF`] character; the story's [`Story::endnotes`] holds one
//! entry per reference in text order (like footnotes). Numbering runs through the document in
//! page order. The endnote frame shows a story that is generated from every endnote: a heading
//! and one numbered paragraph per endnote ([`Document::endnote_text`]); its text isn't typed
//! into, endnotes are edited through their references. Character formatting applied to endnote
//! text in the frame goes into the endnotes ([`Document::keep_endnote_frame_formatting`]).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::attrs::NumberStyle;
use crate::ids::StoryId;
use crate::notes::Footnote;
use crate::story::{BASIC_PARAGRAPH, CharFormat, ParaFormat, Story};

/// Endnote reference character (the number shown in the text).
pub const ENDNOTE_REF: char = '\u{E00F}';

/// Editorial note anchor (Type › Notes): never printed; the note's text is in
/// [`Story::editorial`], one per anchor in text order.
pub const NOTE_MARK: char = '\u{E010}';

/// An editorial note.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialNote {
    pub id: u64,
    pub author: String,
    pub text: String,
}

/// Document Endnote Options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EndnoteOptions {
    pub style: NumberStyle,
    pub start_at: u32,
    pub prefix: String,
    pub suffix: String,
    /// Endnote frame heading (empty: none) and its paragraph style.
    pub heading: String,
    pub heading_style: String,
    /// Endnote entries' paragraph style.
    pub para_style: String,
    /// Between the number and the endnote text.
    pub separator: String,
}

impl Default for EndnoteOptions {
    fn default() -> Self {
        EndnoteOptions {
            style: NumberStyle::Arabic,
            start_at: 1,
            prefix: String::new(),
            suffix: String::new(),
            heading: "Endnotes".into(),
            heading_style: BASIC_PARAGRAPH.into(),
            para_style: BASIC_PARAGRAPH.into(),
            separator: "\t".into(),
        }
    }
}

impl EndnoteOptions {
    pub fn label(&self, n: u32) -> String {
        format!("{}{}{}", self.prefix, self.style.format(n), self.suffix)
    }
}

impl Story {
    /// Index (in [`Story::endnotes`]) of the endnote whose reference is the k-th before `pos`.
    pub fn endnotes_before(&self, pos: usize) -> usize {
        let pos = crate::story::floor_char_boundary(&self.text, pos);
        self.text[..pos].matches(ENDNOTE_REF).count()
    }

    pub fn endnote(&self, id: u64) -> Option<&Footnote> {
        self.endnotes.iter().find(|n| n.id == id).map(|n| &**n)
    }

    /// Mutable endnote (copy-on-write); bumps the story revision.
    pub fn endnote_mut(&mut self, id: u64) -> Option<&mut Footnote> {
        let n = self.endnotes.iter_mut().find(|n| n.id == id)?;
        self.rev = self.rev.wrapping_add(1);
        Some(Arc::make_mut(n))
    }

    /// Insert an endnote reference at `pos` with the given text. Returns the endnote id, or
    /// `None` if the story has no endnote for the new reference.
    pub fn insert_endnote(&mut self, pos: usize, text: &str, para: ParaFormat) -> Option<u64> {
        let pos = crate::story::floor_char_boundary(&self.text, pos.min(self.len()));
        let fmt = self.char_format_at(pos).clone();
        self.insert_with(pos, &ENDNOTE_REF.to_string(), fmt);
        // A file may hold fewer endnotes than references; give every reference one.
        self.fix_endnotes();
        let k = self.endnotes_before(pos);
        let note = Arc::make_mut(self.endnotes.get_mut(k)?);
        note.text = Story::with_text(StoryId(0), text, para);
        Some(note.id)
    }

    /// Insert empty endnotes for `n` new reference characters before which `k` references sit.
    pub(crate) fn endnotes_inserted(&mut self, k: usize, n: usize) {
        // As for footnotes: the largest id kept as ids are given out, and the free-id search past
        // the largest one (`+ 1` overflowed there).
        let mut max = self.endnotes.iter().map(|x| x.id).max().unwrap_or(0);
        for i in 0..n {
            let id = max.checked_add(1).unwrap_or_else(|| crate::ids::next_local_id(self.endnotes.iter().map(|x| x.id)));
            max = max.max(id);
            let mut text = Story::new(StoryId(0));
            text.chars[0].format = CharFormat::default();
            self.endnotes.insert((k + i).min(self.endnotes.len()), Arc::new(Footnote { id, text }));
        }
    }

    /// Make the endnote list match the reference characters (after wholesale text changes).
    pub fn fix_endnotes(&mut self) {
        let n = self.text.matches(ENDNOTE_REF).count();
        if n < self.endnotes.len() {
            self.endnotes.truncate(n);
        } else if n > self.endnotes.len() {
            let k = self.endnotes.len();
            self.endnotes_inserted(k, n - k);
        }
    }

    pub(crate) fn check_endnotes(&self) -> Result<(), String> {
        let n = self.text.matches(ENDNOTE_REF).count();
        if n != self.endnotes.len() {
            return Err(format!("story {}: {n} endnote references, {} endnotes", self.id.0, self.endnotes.len()));
        }
        Ok(())
    }
}

/// `o` without its ids: every item's id 0, and no caption (a caption belongs to the object it was made for).
fn blank_ids(o: &crate::anchored::AnchoredObject) -> crate::anchored::AnchoredObject {
    let mut o = o.clone();
    o.caption_id = None;
    walk_items_mut(&mut o.item, &mut |i| i.id = crate::ItemId(0));
    o
}

/// `to` takes the ids of `from` and its items, item for item (the same object, changed).
fn copy_ids(from: &crate::Item, to: &mut crate::Item) {
    to.id = from.id;
    if let Some(items) = to.children_mut() {
        for (f, t) in from.children().iter().zip(items) {
            copy_ids(f, Arc::make_mut(t));
        }
    }
}

/// Calls `f` on `it` and every item inside it.
fn walk_items_mut(it: &mut crate::Item, f: &mut impl FnMut(&mut crate::Item)) {
    f(it);
    for c in it.children_mut().into_iter().flatten() {
        walk_items_mut(Arc::make_mut(c), f);
    }
}

impl crate::Document {
    /// Number of the first endnote of story `sid`.
    pub fn endnote_start(&self, sid: StoryId) -> u32 {
        self.number_starts().endnote(sid)
    }

    /// The endnote frame's text: the heading, then "number separator text" per endnote, in order.
    pub fn endnote_text(&self, id: StoryId) -> Story {
        self.endnote_text_spans(id).0
    }

    /// [`Self::endnote_text`] and where each endnote's text is in it: (story, endnote id, range).
    fn endnote_text_spans(&self, id: StoryId) -> (Story, Vec<(StoryId, u64, std::ops::Range<usize>)>) {
        let mut spans = Vec::new();
        let o = &self.endnote_options;
        let para = |style: &str| ParaFormat { style: style.to_string(), ..Default::default() };
        let mut out = Story::with_text(id, &o.heading, para(&o.heading_style));
        let mut n = o.start_at;
        for st in self.stories_in_page_order() {
            for note in &st.endnotes {
                let at = out.len();
                let first = at == 0 && o.heading.is_empty();
                if !first {
                    out.insert(at, "\n");
                }
                let pi = out.paras.len() - 1;
                out.paras[pi] = para(&o.para_style);
                let at = out.len();
                out.insert_with(at, &format!("{}{}", o.label(n), o.separator), CharFormat::default());
                let start = out.len();
                let first_xref = out.xrefs.len();
                for (r, f) in note.text.runs() {
                    let at = out.len();
                    out.insert_with(at, &note.text.text[r].replace('\n', " "), f.clone());
                }
                // Its cross-references in place of the blank ones its marks were given, in order, so the frame shows
                // their text, not an unresolved one.
                for (slot, x) in out.xrefs.iter_mut().skip(first_xref).zip(&note.text.xrefs) {
                    *slot = x.clone();
                }
                spans.push((st.id, note.id, start..out.len()));
                n = n.saturating_add(1);
            }
        }
        (out, spans)
    }

    /// What the endnote frame shows for the endnotes' inline objects: `fresh`, the frame's text built from the endnotes,
    /// holds a placeholder for each, and takes a copy of the endnote's own instead. An object holding a text frame stays
    /// a placeholder: its story's thread can show it only once, and the frame is rebuilt at each endnote edit. The ids
    /// are left out ([`blank_ids`]): the frame's own are given when it is rebuilt ([`Self::give_ids`]), so they don't
    /// count as a change.
    fn endnote_objects(&self, fresh: &Story) -> Vec<Arc<crate::anchored::AnchoredObject>> {
        let originals: Vec<Arc<crate::anchored::AnchoredObject>> =
            self.stories_in_page_order().iter().flat_map(|st| st.endnotes.iter().flat_map(|n| n.text.objects.iter().cloned())).collect();
        let mut shown = fresh.objects.clone();
        if originals.len() == shown.len() {
            for (slot, o) in shown.iter_mut().zip(originals) {
                let mut frames = false;
                o.item.walk(&mut |i| frames |= i.text_frame().is_some());
                if !frames {
                    *slot = o;
                }
            }
        }
        shown.iter().map(|o| Arc::new(blank_ids(o))).collect()
    }

    /// Every item of the frame's objects gets an id of its own, as items must.
    fn give_ids(&mut self, objects: &mut [Arc<crate::anchored::AnchoredObject>]) {
        for o in objects {
            walk_items_mut(&mut Arc::make_mut(o).item, &mut |i| i.id = crate::ItemId(self.alloc()));
        }
    }

    /// Character formatting applied to endnote text in the endnote frame since `before` goes
    /// into the endnotes, so rebuilding the frame ([`Self::sync_endnote_story`]) keeps it (#1398).
    /// The endnotes stay the source: only an endnote whose formatting changed in the frame takes
    /// the frame's, and only while the frame's text is unchanged and still lists the endnotes as
    /// they are (a frame left stale by an edit to the endnotes never overwrites them).
    pub fn keep_endnote_frame_formatting(&mut self, before: &crate::Document) {
        let Some(sid) = self.endnote_story else { return };
        let (Some(cur), Some(old)) = (self.stories.get(&sid), before.stories.get(&sid)) else { return };
        // A paragraph style applied in the frame also resets character overrides; that is not
        // formatting of the endnote text, so the frame is rebuilt from the endnotes instead.
        if Arc::ptr_eq(cur, old) || cur.chars == old.chars || cur.text != old.text || cur.paras != old.paras {
            return;
        }
        let (fresh, spans) = self.endnote_text_spans(sid);
        if fresh.text != cur.text {
            return;
        }
        let cur_runs: Vec<_> = cur.runs().collect();
        let old_runs: Vec<_> = old.runs().collect();
        // The runs of `runs` (in order) within `r`, relative to `r.start`.
        let runs_in = |runs: &[(std::ops::Range<usize>, &CharFormat)], r: &std::ops::Range<usize>| -> Vec<(std::ops::Range<usize>, CharFormat)> {
            let first = runs.partition_point(|(x, _)| x.end <= r.start);
            runs[first..]
                .iter()
                .take_while(|(x, _)| x.start < r.end)
                .filter_map(|(x, f)| {
                    let (a, b) = (x.start.max(r.start), x.end.min(r.end));
                    (a < b).then(|| (a - r.start..b - r.start, (*f).clone()))
                })
                .collect()
        };
        let mut changed = Vec::new();
        for (owner, id, r) in spans {
            let now = runs_in(&cur_runs, &r);
            if now != runs_in(&old_runs, &r) {
                changed.push((owner, id, r.len(), now));
            }
        }
        for (owner, id, len, runs) in changed {
            let Some(note) = self.story_mut(owner).and_then(|st| st.endnote_mut(id)) else { continue };
            if note.text.len() != len {
                continue;
            }
            for (r, f) in runs {
                note.text.format_chars(r, |c| *c = f.clone());
            }
        }
    }

    /// An inline object changed in the endnote frame since `before` (resized, refilled) goes into its endnote, so
    /// rebuilding the frame ([`Self::sync_endnote_story`]) keeps the change. As with formatting, only while the frame's
    /// text is unchanged and its old objects showed the endnotes' as they are; the endnote's object keeps its own ids.
    pub fn keep_endnote_frame_objects(&mut self, before: &crate::Document) {
        let Some(sid) = self.endnote_story else { return };
        let (Some(cur), Some(old)) = (self.stories.get(&sid).cloned(), before.stories.get(&sid)) else { return };
        if Arc::ptr_eq(&cur, old) || cur.text != old.text || cur.objects.len() != old.objects.len() {
            return;
        }
        // Each frame object's endnote object, in the frame's order: (story, endnote id, index in the endnote).
        let homes: Vec<(StoryId, u64, usize)> = self
            .stories_in_page_order()
            .iter()
            .flat_map(|st| st.endnotes.iter().flat_map(move |n| (0..n.text.objects.len()).map(move |k| (st.id, n.id, k))))
            .collect();
        if homes.len() != cur.objects.len() {
            return;
        }
        for (k, (owner, id, at)) in homes.into_iter().enumerate() {
            let (now, was) = (&cur.objects[k], &old.objects[k]);
            if blank_ids(now) == blank_ids(was) {
                continue;
            }
            let Some(note) = self.story_mut(owner).and_then(|st| st.endnote_mut(id)) else { continue };
            let Some(source) = note.text.objects.get_mut(at) else { continue };
            // A placeholder for an object holding a text frame, or a frame that didn't show this object as it is.
            let mut frames = false;
            source.item.walk(&mut |i| frames |= i.text_frame().is_some());
            if frames || blank_ids(source) != blank_ids(was) {
                continue;
            }
            let mut changed = (**now).clone();
            changed.caption_id = source.caption_id;
            copy_ids(&source.item, &mut changed.item);
            *source = Arc::new(changed);
        }
    }

    /// A cross-reference changed in the endnote frame since `before` (its format set) goes into its endnote, so
    /// rebuilding the frame keeps the change. Only while the frame's text is unchanged and its old cross-references were
    /// the endnotes' as they are.
    pub fn keep_endnote_frame_xrefs(&mut self, before: &crate::Document) {
        let Some(sid) = self.endnote_story else { return };
        let (Some(cur), Some(old)) = (self.stories.get(&sid).cloned(), before.stories.get(&sid)) else { return };
        if Arc::ptr_eq(&cur, old) || cur.text != old.text || cur.xrefs.len() != old.xrefs.len() || cur.xrefs == old.xrefs {
            return;
        }
        // Each frame cross-reference's endnote one, in the frame's order: (story, endnote id, index in the endnote).
        let homes: Vec<(StoryId, u64, usize)> = self
            .stories_in_page_order()
            .iter()
            .flat_map(|st| st.endnotes.iter().flat_map(move |n| (0..n.text.xrefs.len()).map(move |k| (st.id, n.id, k))))
            .collect();
        if homes.len() != cur.xrefs.len() {
            return;
        }
        for (k, (owner, id, at)) in homes.into_iter().enumerate() {
            if cur.xrefs[k] == old.xrefs[k] {
                continue;
            }
            let Some(source) = self.story_mut(owner).and_then(|st| st.endnote_mut(id)).and_then(|n| n.text.xrefs.get_mut(at)) else { continue };
            if *source == old.xrefs[k] {
                *source = cur.xrefs[k].clone();
            }
        }
    }

    /// Bring the endnote frame's story up to date with the endnotes (after any edit).
    pub fn sync_endnote_story(&mut self) {
        let Some(sid) = self.endnote_story else { return };
        let Some(cur) = self.stories.get(&sid) else {
            self.endnote_story = None;
            return;
        };
        let mut fresh = self.endnote_text(sid);
        // An endnote's object changed on its own (its fill, its size) changes the frame as its text does.
        let objects = self.endnote_objects(&fresh);
        let same_objects = cur.objects.len() == objects.len() && cur.objects.iter().zip(&objects).all(|(a, b)| blank_ids(a) == **b);
        if cur.text == fresh.text && cur.paras == fresh.paras && cur.chars == fresh.chars && cur.xrefs == fresh.xrefs && same_objects {
            return;
        }
        fresh.objects = objects;
        self.give_ids(&mut fresh.objects);
        let Some(st) = self.stories.get_mut(&sid) else { return };
        let st = Arc::make_mut(st);
        let (frames, rev) = (std::mem::take(&mut st.frames), st.rev);
        *st = Story { frames, rev: rev.wrapping_add(1), ..fresh };
    }
}
