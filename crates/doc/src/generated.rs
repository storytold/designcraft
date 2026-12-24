//! The text composition generates (list labels and cross-references), for exports that write a
//! story's text rather than its composed lines.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use crate::numbering::{ListCounters, NumberStarts};
use crate::story::ParaFormat;
use crate::xref::XrefValues;
use crate::{ANCHOR_MARK, CrossRef, Document, ListCounter, ListType, ParaProps, Story, StoryId, XREF_MARK, xref};

/// Bytes of generated text one export may write: one long paragraph or stored value referenced
/// many times would otherwise multiply into the output.
pub const MAX_GENERATED_BYTES: usize = 64 * 1024 * 1024;

/// `s`, taken from the `left` bytes an export may still generate; empty when it doesn't fit.
pub fn within(s: String, left: &mut usize) -> String {
    match left.checked_sub(s.len()) {
        Some(rest) => {
            *left = rest;
            s
        }
        None => String::new(),
    }
}

/// The list labels of a story's paragraphs, numbered as composition numbers them
/// ([`ListCounter`]): through the story, so a paragraph outside the list, an empty one or a table
/// between numbered paragraphs doesn't restart the count. Empty and tracked-deleted paragraphs
/// take no label, nor a number, nor does a table's own paragraph in the default list. A named
/// list counts its own paragraphs, after those of the stories before when it continues across
/// stories.
pub struct ListLabels<'a> {
    doc: &'a Document,
    st: &'a Story,
    deleted: Vec<bool>,
    unnamed: ListCounter,
    named: HashMap<String, ListCounter>,
    /// A story's paragraphs mostly repeat a few formats: the first few are resolved once each.
    resolved: Vec<(&'a ParaFormat, ParaProps)>,
    /// By table id, where each cell's named lists start (by cell index), once its anchor
    /// paragraph is counted.
    cells: HashMap<u64, Vec<Option<Arc<ListCounters>>>>,
}

impl<'a> ListLabels<'a> {
    /// `ranges` are `st`'s paragraphs.
    pub fn new(doc: &'a Document, st: &'a Story, ranges: &[Range<usize>]) -> Self {
        ListLabels {
            doc,
            st,
            deleted: st.deleted_paras(ranges),
            unnamed: ListCounter::default(),
            named: HashMap::new(),
            resolved: Vec::new(),
            cells: HashMap::new(),
        }
    }

    /// Named lists start from `counters`: a table cell's text continues its host story's lists.
    #[must_use]
    pub fn starting_from(mut self, counters: &ListCounters) -> Self {
        self.named = counters.clone();
        self
    }

    /// Where each cell of table `table` starts its named lists (by cell index; see
    /// [`crate::numbering::cell_list_starts`]), once the table's anchor paragraph is counted.
    pub fn cell_starts(&self, table: u64) -> &[Option<Arc<ListCounters>>] {
        self.cells.get(&table).map_or(&[], Vec::as_slice)
    }

    /// Counts paragraph `k` (the bytes `r`) and returns its label, if it has one and it is
    /// `wanted`. Call for every paragraph, in order.
    pub fn next<'s>(&mut self, k: usize, r: &Range<usize>, wanted: bool, starts: &dyn Fn() -> &'s NumberStarts) -> Option<String> {
        let label = self.visit(k, r, starts, |pp, n| wanted.then(|| n.map_or_else(|| pp.bullet_label(), |n| pp.number_label_in(n))));
        label.flatten()
    }

    /// [`ListLabels::next`] giving `f` the paragraph's attributes and, when it is numbered, the
    /// count at it; `None` when it has no label.
    fn visit<'s, T>(
        &mut self,
        k: usize,
        r: &Range<usize>,
        starts: &dyn Fn() -> &'s NumberStarts,
        f: impl FnOnce(&ParaProps, Option<&ListCounter>) -> T,
    ) -> Option<T> {
        const KEPT: usize = 32;
        if r.is_empty() || self.deleted.get(k).copied().unwrap_or(false) {
            return None;
        }
        let format = self.st.paras.get(k)?;
        let local;
        let pp = match self.resolved.iter().position(|(g, _)| g.style == format.style && g.para == format.para) {
            Some(i) => &self.resolved.get(i)?.1,
            None if self.resolved.len() < KEPT => {
                self.resolved.push((format, self.doc.styles.resolve_para(format).0));
                &self.resolved.last()?.1
            }
            None => {
                local = self.doc.styles.resolve_para(format).0;
                &local
            }
        };
        let label = match pp.list_type {
            ListType::None => None,
            ListType::Bullets => Some(f(pp, None)),
            ListType::Numbers if pp.list_name.is_empty() && self.st.para_table(k).is_some() => None,
            ListType::Numbers => {
                let counter = if pp.list_name.is_empty() {
                    &mut self.unnamed
                } else {
                    let (doc, st) = (self.doc, self.st);
                    self.named.entry(pp.list_name.clone()).or_insert_with(|| {
                        let continues = doc.settings.lists.iter().any(|l| l.name == pp.list_name && l.continue_across_stories);
                        if continues { starts().list(st.id, &pp.list_name) } else { Default::default() }
                    })
                };
                counter.advance(pp);
                Some(f(pp, Some(counter)))
            }
        };
        // A table's cells number on from its anchor paragraph.
        if let Some(table) = self.st.para_table(k) {
            let (doc, st) = (self.doc, self.st);
            let init = |name: &str| {
                let continues = doc.settings.lists.iter().any(|l| l.name == name && l.continue_across_stories);
                if continues { starts().list(st.id, name) } else { ListCounter::default() }
            };
            let cells = crate::numbering::cell_list_starts(doc, table, &mut self.named, &init);
            self.cells.insert(table.id, cells);
        }
        label
    }
}

/// The cross-references of one story, found by the byte offsets of their marks.
pub struct StoryXrefs<'a> {
    st: &'a Story,
    marks: Vec<usize>,
}

impl<'a> StoryXrefs<'a> {
    pub fn new(st: &'a Story) -> Self {
        let marks = if st.xrefs.is_empty() { Vec::new() } else { st.text.match_indices(XREF_MARK).map(|(i, _)| i).collect() };
        StoryXrefs { st, marks }
    }

    /// What the cross-reference marked at byte `pos` shows, with the page it holds
    /// ([`CrossRef::page`]), taken from `left` ([`within`]). A tab in it is a space: exports use
    /// tabs between columns.
    pub fn shown<'s>(&self, targets: &XrefTargets, pos: usize, starts: &dyn Fn() -> &'s NumberStarts, left: &mut usize) -> String {
        let x = self.marks.binary_search(&pos).ok().and_then(|k| self.st.xrefs.get(k));
        let Some(x) = x.filter(|_| *left > 0) else { return String::new() };
        let text = targets.shown(x, x.page.as_deref(), starts, *left);
        within(text.unwrap_or_default().replace('\t', " "), left)
    }

    /// The visible text of `r` (`spans`: [`Document::visible_spans`] of the story) with each
    /// cross-reference mark replaced by what it shows. Other markers stay.
    pub fn visible_text<'s>(
        &self,
        targets: &XrefTargets,
        spans: &[Range<usize>],
        r: Range<usize>,
        starts: &dyn Fn() -> &'s NumberStarts,
        left: &mut usize,
    ) -> String {
        let mut out = String::new();
        for s in spans.iter().skip(spans.partition_point(|s| s.end <= r.start)).take_while(|s| s.start < r.end) {
            let a = s.start.max(r.start);
            for (i, c) in self.st.text.get(a..s.end.min(r.end)).unwrap_or_default().char_indices() {
                if c == XREF_MARK {
                    out.push_str(&self.shown(targets, a + i, starts, left));
                } else {
                    out.push(c);
                }
            }
        }
        out
    }
}

/// A story cross-references point into.
struct TargetStory<'d> {
    st: &'d Story,
    /// Byte offset and name of each text anchor, by id.
    anchors: HashMap<u64, (usize, &'d str)>,
    ranges: Vec<Range<usize>>,
    /// [`Document::visible_spans`], once a paragraph's text is asked for.
    spans: OnceCell<Vec<Range<usize>>>,
    /// The count at each numbered paragraph, once one is asked for.
    numbers: OnceCell<Vec<Option<ListCounter>>>,
}

/// What cross-references read of their destinations. Each destination story is read once, so one
/// value serves all the references of an export or a composition.
pub struct XrefTargets<'d> {
    doc: &'d Document,
    stories: RefCell<HashMap<StoryId, Rc<TargetStory<'d>>>>,
}

impl<'d> XrefTargets<'d> {
    pub fn new(doc: &'d Document) -> Self {
        XrefTargets { doc, stories: RefCell::new(HashMap::new()) }
    }

    fn story(&self, sid: StoryId) -> Option<Rc<TargetStory<'d>>> {
        if let Some(t) = self.stories.borrow().get(&sid) {
            return Some(t.clone());
        }
        let st = self.doc.story(sid)?;
        let mut anchors = HashMap::new();
        for ((pos, _), a) in st.text.match_indices(ANCHOR_MARK).zip(&st.anchors) {
            anchors.entry(a.id).or_insert((pos, a.name.as_str()));
        }
        let t = Rc::new(TargetStory { st, anchors, ranges: st.para_ranges(), spans: OnceCell::new(), numbers: OnceCell::new() });
        self.stories.borrow_mut().insert(sid, t.clone());
        Some(t)
    }

    /// The story, byte and name of anchor `id`.
    fn anchor(&self, id: u64) -> Option<(Rc<TargetStory<'d>>, usize, &'d str)> {
        if id == 0 {
            return None;
        }
        let at = |sid| {
            let t = self.story(sid)?;
            let (pos, name) = *t.anchors.get(&id)?;
            Some((t, pos, name))
        };
        // The story the id was created in first, as [`Document::find_anchor`] does.
        at(StoryId(id >> 24)).or_else(|| self.doc.stories.iter().filter(|(_, st)| !st.anchors.is_empty()).find_map(|(sid, _)| at(*sid)))
    }

    /// [`Document::xref_values_with`].
    pub fn values<'s>(&self, id: u64, starts: &dyn Fn() -> &'s NumberStarts) -> Option<XrefValues> {
        let (t, pos, anchor_name) = self.anchor(id)?;
        let pi = t.ranges.partition_point(|r| r.end < pos);
        let r = t.ranges.get(pi)?.clone();
        let (pp, _) = self.doc.styles.resolve_para(t.st.paras.get(pi)?);
        let para_num = match pp.list_type {
            ListType::Numbers if !r.is_empty() => {
                let numbers = t.numbers.get_or_init(|| {
                    let mut labels = ListLabels::new(self.doc, t.st, &t.ranges);
                    let each = t.ranges.iter().enumerate();
                    each.map(|(k, r)| labels.visit(k, r, starts, |_, n| n.cloned()).flatten()).collect()
                });
                numbers.get(pi).and_then(Option::as_ref).map(|n| pp.number_label_in(n).trim_end().to_string()).unwrap_or_default()
            }
            _ => String::new(),
        };
        // The paragraph as it shows: hidden conditional text and tracked deletions left out.
        let spans = t.spans.get_or_init(|| self.doc.visible_spans(t.st));
        Some(XrefValues {
            para: xref::clean(&Document::visible_text(t.st, spans, r)),
            para_num,
            page: String::new(),
            anchor_name: anchor_name.to_string(),
            chapter: self.doc.chapter_label(),
            file_name: self.doc.title.clone(),
        })
    }

    /// What cross-reference `x` shows when its destination is on the page named `page`: "??" when
    /// the destination is gone, unless the text was edited. `None` when it is over `max` bytes.
    pub fn shown<'s>(&self, x: &CrossRef, page: Option<&str>, starts: &dyn Fn() -> &'s NumberStarts, max: usize) -> Option<String> {
        // Edited text stays as typed; its page numbers still follow the destination, or show the
        // page last shown when the destination is gone (as in InDesign).
        if let Some(t) = &x.text {
            let live = page.filter(|_| self.anchor(x.target).is_some());
            let page = live.or(x.page.as_deref()).unwrap_or("?");
            // The page numbers take the place of their blocks.
            let blocks = t.matches(xref::PAGE_NUM_BLOCK).count();
            let kept = t.len().saturating_sub(blocks.saturating_mul(xref::PAGE_NUM_BLOCK.len()));
            let len = blocks.saturating_mul(page.len()).saturating_add(kept);
            return (len <= max).then(|| xref::expand_edited(t, page));
        }
        let Some(mut v) = self.values(x.target, starts) else { return Some("??".into()) };
        v.page = page.unwrap_or("?").to_string();
        let def = self.doc.xref_format(&x.format).map_or("<fullPara />", |f| f.definition.as_str());
        xref::expand_within(def, &v, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::NewDocument;

    /// A long destination referenced many times can't grow past what is left.
    #[test]
    fn cross_reference_text_stays_within_the_budget() {
        let doc = Document::new(&NewDocument::default());
        let x = CrossRef { target: 0, format: String::new(), text: Some("<pageNum />".repeat(100)), page: Some("12345678901234567890".into()) };
        let starts = doc.number_starts();
        assert!(XrefTargets::new(&doc).shown(&x, None, &|| &starts, 100).is_none());
        let v = xref::XrefValues { para: "long ".repeat(100), ..Default::default() };
        assert!(xref::expand_within(&"<paraText />".repeat(100), &v, 1000).is_none());
        let mut left = 3;
        assert_eq!(within("four".into(), &mut left), "");
        assert_eq!(left, 3);
    }

    /// A paragraph reference leaves out the destination's hidden and tracked-deleted text.
    #[test]
    fn paragraph_references_leave_out_hidden_and_deleted_text() {
        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (_, sid) = doc
            .add_text_frame(
                crate::SpreadRef::Doc(0),
                designcraft_geom::Rect::new(0.0, 0.0, 100.0, 100.0),
                layer,
                "Ziel geheim alt hier",
                Default::default(),
            )
            .unwrap();
        doc.conditions.push(crate::Condition { name: "intern".into(), color: [0; 3], visible: false });
        let st = doc.story_mut(sid).unwrap();
        st.format_chars(5..12, |f| f.over.conditions = Some(vec!["intern".into()]));
        st.format_chars(12..16, |f| f.over.change = Some(crate::ChangeMark::Deleted));
        let id = st.insert_anchor(0, "Ziel");
        let starts = doc.number_starts();
        let values = XrefTargets::new(&doc).values(id, &|| &starts).unwrap();
        assert_eq!(values.para, "Ziel hier");
    }

    /// Edited text is measured with its page numbers in place of the blocks, not beside them.
    #[test]
    fn edited_text_that_just_fits_is_kept() {
        let doc = Document::new(&NewDocument::default());
        let x = CrossRef { target: 0, format: String::new(), text: Some("<pageNum /><pageNum />".into()), page: Some("1".into()) };
        let starts = doc.number_starts();
        assert_eq!(XrefTargets::new(&doc).shown(&x, None, &|| &starts, 2).as_deref(), Some("11"));
        assert!(XrefTargets::new(&doc).shown(&x, None, &|| &starts, 1).is_none());
    }

    /// Exports read a destination story once, however many references point into it.
    #[test]
    fn a_destination_story_is_read_once() {
        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (_, sid) = doc
            .add_text_frame(crate::SpreadRef::Doc(0), designcraft_geom::Rect::new(0.0, 0.0, 100.0, 100.0), layer, "Ziel", Default::default())
            .unwrap();
        let id = doc.story_mut(sid).unwrap().insert_anchor(0, "Ziel");
        let starts = doc.number_starts();
        let targets = XrefTargets::new(&doc);
        assert!(targets.values(id, &|| &starts).is_some());
        let first = targets.story(sid).unwrap();
        assert!(targets.values(id, &|| &starts).is_some());
        assert!(Rc::ptr_eq(&first, &targets.story(sid).unwrap()));
    }
}
