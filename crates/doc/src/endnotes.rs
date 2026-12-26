//! Endnotes (Type › Insert Endnote).
//!
//! An endnote reference is an [`ENDNOTE_REF`] character; the story's [`Story::endnotes`] holds one
//! entry per reference in text order (like footnotes). Numbering runs through the document in
//! page order. The endnote frame shows a story that is generated from every endnote: a heading
//! and one numbered paragraph per endnote ([`Document::endnote_text`]); its text isn't typed
//! into directly: text typed in an endnote's entry ([`Document::keep_endnote_frame_text`]) and
//! character formatting applied there ([`Document::keep_endnote_frame_formatting`]) go into the
//! endnote, and the frame is generated again from the endnotes.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::attrs::NumberStyle;
use crate::ids::StoryId;
use crate::marks::EndnoteKind;
use crate::notes::Footnote;
use crate::story::{BASIC_PARAGRAPH, CharFormat, CharRun, ParaFormat, Story};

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
        self.point_index_before::<EndnoteKind>(pos)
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
        let pos = crate::story::floor_char_boundary(&self.text, pos);
        let fmt = self.char_format_at(pos).clone();
        let text = Story::with_text(StoryId(0), text, para);
        let k = self.insert_point_with::<EndnoteKind>(pos, fmt, |blank| Footnote { id: blank.id, text });
        self.endnotes.get(k).map(|n| n.id)
    }
}

/// One replacement a command made in a story's text: `old`, a byte range of the text as it was before the command,
/// became `new_len` bytes. A command that knows its replacements (Find/Change) passes them to
/// [`Document::keep_endnote_frame_text`], so they reach the endnotes where they were made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub old: std::ops::Range<usize>,
    pub new_len: usize,
    /// The edit takes out the endnote text in `old` as it is stored, returns included (rejecting a tracked insertion),
    /// rather than text as the frame shows it (Find/Change), where a space may stand for a return.
    pub as_stored: bool,
}

/// Whether `edits` (in order, not overlapping, at character boundaries of `old`) turn `old` into `new`, and nothing
/// else does.
fn edits_make(old: &str, new: &str, edits: &[TextEdit]) -> bool {
    let (mut at_old, mut at_new) = (0, 0);
    for e in edits {
        if e.old.start < at_old || e.old.end < e.old.start || !old.is_char_boundary(e.old.start) || !old.is_char_boundary(e.old.end) {
            return false;
        }
        let same = &old[at_old..e.old.start];
        if new.get(at_new..at_new + same.len()) != Some(same) || !new.is_char_boundary(at_new + same.len() + e.new_len) {
            return false;
        }
        at_new += same.len() + e.new_len;
        at_old = e.old.end;
    }
    new.get(at_new..) == Some(&old[at_old..])
}

/// The most places a change without a caret is weighed at, where repeated text leaves its place open: past it, the
/// change is refused rather than weighed at every one.
const MOST_PLACES: usize = 64;

/// Where an endnote's text is in the endnote frame's text: (its story, its id, the range).
type NoteSpan = (StoryId, u64, std::ops::Range<usize>);

/// Whether the edit of `old`, not within endnote text `span`, takes in some of it: they share a character. An empty
/// endnote has none to share, so generated text around it doesn't cross into it.
fn crosses(span: &std::ops::Range<usize>, old: &std::ops::Range<usize>) -> bool {
    span.start.max(old.start) < span.end.min(old.end)
}

/// Marks an endnote's text can't hold: an edit in the frame that brings one in is dropped by the rebuild.
const MARKS: [char; 8] = [
    crate::notes::FOOTNOTE_REF,
    ENDNOTE_REF,
    NOTE_MARK,
    crate::anchored::OBJECT_MARK,
    crate::xref::ANCHOR_MARK,
    crate::xref::XREF_MARK,
    crate::index::INDEX_MARK,
    crate::story::TABLE_ANCHOR,
];

/// Why an edit in the endnote frame is refused.
const CROSSES: &str =
    "the change runs from an endnote's text into its number or the frame's heading, which come from the endnotes: change the endnote's text alone";
const TAKES_RETURN: &str =
    "the change takes in a paragraph return of an endnote, which the endnote frame shows as a space: change that endnote's text with the caret in it";
const PLACE_OPEN: &str = "the change could have been in more than one place in the endnote frame: change the endnote's text with the caret in it";

/// The runs of `st` within `x`, relative to `x.start`.
fn runs_in(st: &Story, x: std::ops::Range<usize>) -> Vec<(std::ops::Range<usize>, CharFormat)> {
    st.runs()
        .filter_map(|(y, f)| {
            let (u, v) = (y.start.max(x.start), y.end.min(x.end));
            (u < v).then(|| (u - x.start..v - x.start, f.clone()))
        })
        .collect()
}

/// The text of `x` in `st` with its formats, run by run.
fn pieces(st: &Story, x: std::ops::Range<usize>) -> Vec<(String, CharFormat)> {
    st.runs()
        .filter_map(|(y, f)| {
            let (u, v) = (y.start.max(x.start), y.end.min(x.end));
            (u < v).then(|| (st.text[u..v].to_owned(), f.clone()))
        })
        .collect()
}

/// Puts each return of `stored` back where `new` (as long, from the frame) still shows a space for it.
fn keep_returns(new: &mut [(String, CharFormat)], stored: &str) {
    let mut at = 0;
    for (t, _) in new.iter_mut() {
        let len = t.len();
        let fixed: Vec<u8> =
            t.bytes().enumerate().map(|(k, c)| if c == b' ' && stored.as_bytes().get(at + k) == Some(&b'\n') { b'\n' } else { c }).collect();
        if let Ok(fixed) = String::from_utf8(fixed) {
            *t = fixed;
        }
        at += len;
    }
}

/// `text` with each of `replacements` (in order, not overlapping) made, built once: the text between them keeps its runs
/// and paragraphs, a return taken out joins its paragraph to the one before (which keeps its format), and a return
/// brought in starts a paragraph like the stored one it is made in, as [`replace_with`] makes them one at a time (last
/// first). Many replacements
/// in a long endnote cost one pass, not one pass each. An endnote's text holds no marks or tables to carry.
fn rebuild_with(text: &Story, replacements: Vec<(std::ops::Range<usize>, Vec<(String, CharFormat)>)>) -> Story {
    let mut out = Story { text: String::with_capacity(text.len()), chars: Vec::new(), paras: Vec::new(), ..text.clone() };
    let mut paras = vec![text.paras.first().cloned().unwrap_or_default()];
    // The next stored paragraph a kept return starts.
    let mut next = 1;
    let append = |out: &mut Story, paras: &mut Vec<ParaFormat>, t: &str, f: CharFormat, starts: &mut dyn FnMut() -> ParaFormat| {
        for _ in t.matches('\n') {
            paras.push(starts());
        }
        let at = out.text.len();
        out.insert_with_raw(at, t, f);
    };
    // Emptied, the endnote keeps one empty run in the format where its text started, as a deletion leaves it.
    let typing = text.char_format_at(replacements.first().map_or(0, |(was, _)| was.start)).clone();
    let mut at = 0;
    for (was, new) in replacements {
        for (t, f) in pieces(text, at..was.start) {
            append(&mut out, &mut paras, &t, f, &mut || {
                next += 1;
                text.paras.get(next - 1).cloned().unwrap_or_default()
            });
        }
        // A return brought in starts a paragraph like the stored one it is made in.
        let here = text.paras.get(next - 1).cloned().unwrap_or_default();
        next += text.text.get(was.clone()).map_or(0, |t| t.matches('\n').count());
        for (t, f) in new {
            append(&mut out, &mut paras, &t, f, &mut || here.clone());
        }
        at = was.end;
    }
    for (t, f) in pieces(text, at..text.len()) {
        append(&mut out, &mut paras, &t, f, &mut || {
            next += 1;
            text.paras.get(next - 1).cloned().unwrap_or_default()
        });
    }
    out.paras = paras;
    if out.chars.is_empty() {
        out.chars.push(CharRun { len: 0, format: typing });
    }
    out.rev = text.rev.wrapping_add(1);
    out
}

/// Replaces `was` in `text` with `new`, run by run.
fn replace_with(text: &mut Story, was: std::ops::Range<usize>, new: Vec<(String, CharFormat)>) {
    text.delete(was.clone());
    let mut at = was.start;
    for (t, f) in new {
        text.insert_with(at, &t, f);
        at += t.len();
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

    /// Where endnote `id` of story `owner` has its text in the endnote frame's text as generated now (after the number
    /// and separator): its start and end, in bytes.
    pub fn endnote_frame_span(&self, owner: StoryId, id: u64) -> Option<std::ops::Range<usize>> {
        let sid = self.endnote_story?;
        self.endnote_text_spans(sid).1.into_iter().find(|(o, n, _)| (*o, *n) == (owner, id)).map(|(_, _, r)| r)
    }

    /// Where each endnote's text is in the endnote frame's text, (story, endnote id, range), while the frame shows the
    /// endnotes as they are; empty without an endnote frame, or when it doesn't.
    pub fn endnote_frame_spans(&self) -> Vec<(StoryId, u64, std::ops::Range<usize>)> {
        let Some(sid) = self.endnote_story else { return Vec::new() };
        let (listed, spans) = self.endnote_text_spans(sid);
        if self.stories.get(&sid).is_some_and(|st| st.text == listed.text) { spans } else { Vec::new() }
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
                for (r, f) in note.text.runs() {
                    let at = out.len();
                    out.insert_with(at, &note.text.text[r].replace('\n', " "), f.clone());
                }
                spans.push((st.id, note.id, start..out.len()));
                n = n.saturating_add(1);
            }
        }
        (out, spans)
    }

    /// Text typed, deleted, pasted or changed in the endnote frame since `before` goes into the endnote it was in, so
    /// rebuilding the frame ([`Self::sync_endnote_story`]) keeps it (#3525). The endnotes stay the source: only edits
    /// within endnotes' text, in a frame that listed the endnotes as they were, are kept. The numbers, separators and
    /// heading are generated, so an edit to them alone is dropped by the rebuild. An endnote's paragraphs show as one line
    /// in the frame (each return as a space of the same length), so positions in the frame are positions in the endnote.
    ///
    /// `edits`, the replacements the command made in the frame's text (Find/Change), place each change exactly. Without
    /// them the one changed stretch is found by comparing the texts, which can leave its place open where text repeats:
    /// deleting a generated "1\t" just before an endnote that starts with "1\t" reads the same as deleting the endnote's
    /// own. `caret`, the caret in the frame after typing (it ends the new text), says which; without it the edit is kept
    /// only when every place it could have been (at most [`MOST_PLACES`]) leaves the endnote the same. Formats changed on
    /// the endnote's text around the edit (a deletion marked by Track Changes, while the typing replacing it is inserted)
    /// go into the endnote with the edit.
    ///
    /// Text holding a mark an endnote can't hold isn't made there: the rebuild drops it. Any other edit in an endnote's
    /// text that can't be kept as made is refused, with the reason, so the command changes nothing rather than report what
    /// the rebuild would undo: one that crosses from an endnote into generated text, takes out a return the frame shows as
    /// a space without a caret placing it there, or whose place can't be told.
    ///
    /// Returns, for each of `edits` in order, whether its endnote kept it: one in generated text, holding a mark, or in
    /// an endnote the same command took out or changed itself is not kept (the rebuild undoes it), so the command
    /// doesn't count it. Empty without `edits`.
    pub fn keep_endnote_frame_text(
        &mut self,
        before: &crate::Document,
        caret: Option<usize>,
        edits: Option<&[TextEdit]>,
    ) -> Result<Vec<bool>, String> {
        let all = |kept: bool| vec![kept; edits.map_or(0, <[TextEdit]>::len)];
        let Some(sid) = self.endnote_story else { return Ok(all(true)) };
        let (Some(cur), Some(old)) = (self.stories.get(&sid).cloned(), before.stories.get(&sid).cloned()) else { return Ok(all(true)) };
        if Arc::ptr_eq(&cur, &old) || cur.text == old.text {
            return Ok(all(true));
        }
        let (listed, spans) = before.endnote_text_spans(sid);
        if listed.text != old.text {
            // A frame that didn't list the endnotes as they were: the rebuild replaces all of it.
            return Ok(all(false));
        }
        let edits = edits.filter(|e| edits_make(&old.text, &cur.text, e));
        if let Some(edits) = edits {
            // The command's own replacements are placed exactly, so they go into the endnotes that are still there as
            // they were, whatever else the command did (a Change All that also took out a body reference).
            return self.keep_frame_edits(before, &cur, &spans, edits);
        }
        // An edit that changed endnote text itself (Accept All, `endnote.edit`) changes the frame only through it:
        // that is not typing in the frame, and taking it again would apply it twice.
        let notes_changed = self.stories.iter().any(|(id, st)| {
            let was = before.stories.get(id).map_or(&[][..], |b| &b.endnotes[..]);
            st.endnotes.len() != was.len() || st.endnotes.iter().zip(was).any(|(n, w)| !Arc::ptr_eq(n, w) && n.text.text != w.text.text)
        });
        if notes_changed {
            return Ok(Vec::new());
        }
        self.keep_frame_stretch(before, &old, &cur, &spans, caret).map(|_| Vec::new())
    }

    /// [`Self::keep_endnote_frame_text`] with the command's own replacements: each goes into its endnote where it was
    /// made, and the text between them stays the endnote's own. An endnote the command took out, or changed itself,
    /// keeps none of them.
    fn keep_frame_edits(&mut self, before: &crate::Document, cur: &Story, spans: &[NoteSpan], edits: &[TextEdit]) -> Result<Vec<bool>, String> {
        let mut plan = Vec::new();
        let mut kept = vec![false; edits.len()];
        let (mut at_old, mut at_new) = (0, 0);
        for (k, e) in edits.iter().enumerate() {
            at_new += e.old.start - at_old;
            at_old = e.old.end;
            let new = at_new..at_new + e.new_len;
            at_new = new.end;
            let Some((owner, id, r)) = spans.iter().find(|(_, _, r)| r.start <= e.old.start && e.old.end <= r.end) else {
                if spans.iter().any(|(_, _, r)| crosses(r, &e.old)) {
                    return Err(CROSSES.into());
                }
                // Generated text alone: the rebuild puts it back.
                continue;
            };
            // Text holding a mark an endnote can't hold isn't made in the frame: the rebuild drops the edit.
            if cur.text[new.clone()].contains(MARKS) {
                continue;
            }
            let was = e.old.start - r.start..e.old.end - r.start;
            let Some(stored) = before.stories.get(owner).and_then(|st| st.endnote(*id)) else { continue };
            // Taken out by the same command (its reference went), or changed by it directly: not this edit's to change.
            let now = self.story(*owner).and_then(|st| st.endnote(*id));
            if now.is_none_or(|n| n.text.text != stored.text.text) {
                continue;
            }
            if stored.text.text.get(was.clone()).is_none_or(|t| t.contains('\n') && !e.as_stored) {
                return Err(TAKES_RETURN.into());
            }
            kept[k] = true;
            plan.push((*owner, *id, was, pieces(cur, new)));
        }
        // Each endnote is built once from all its replacements (they come in order, an endnote's together).
        let mut plan = plan.into_iter().peekable();
        while let Some((owner, id, was, new)) = plan.next() {
            let mut replacements = vec![(was, new)];
            while let Some((_, _, was, new)) = plan.next_if(|(o, n, _, _)| (*o, *n) == (owner, id)) {
                replacements.push((was, new));
            }
            if let Some(note) = self.story_mut(owner).and_then(|st| st.endnote_mut(id)) {
                note.text = rebuild_with(&note.text, replacements);
            }
        }
        Ok(kept)
    }

    /// [`Self::keep_endnote_frame_text`] by comparing the texts: the one changed stretch, placed by the caret or, without
    /// one, wherever it leaves the endnote the same.
    fn keep_frame_stretch(
        &mut self,
        before: &crate::Document,
        old: &Story,
        cur: &Story,
        spans: &[NoteSpan],
        caret: Option<usize>,
    ) -> Result<(), String> {
        // The one changed range: `old[p..old_end]` became `cur[p..new_end]`.
        let (a, b) = (old.text.as_bytes(), cur.text.as_bytes());
        let mut p = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        while !old.text.is_char_boundary(p) {
            p = p.saturating_sub(1);
        }
        let room = a.len().min(b.len()).saturating_sub(p);
        let mut s = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
        while !old.text.is_char_boundary(a.len() - s) || !cur.text.is_char_boundary(b.len() - s) {
            s = s.saturating_sub(1);
        }
        let (dl, nl) = (a.len() - s - p, b.len() - s - p);
        // Every place the same change could have been: it can move one byte left while the byte it gives up at its end
        // is the one it takes in at its start, in the old text and the new alike.
        let mut first = p;
        while first > 0 && a[first - 1 + dl] == b[first - 1 + nl] {
            first -= 1;
        }
        let whole = |q: usize| {
            old.text.is_char_boundary(q) && old.text.is_char_boundary(q + dl) && cur.text.is_char_boundary(q) && cur.text.is_char_boundary(q + nl)
        };
        let places: Vec<usize> = (first..=p).filter(|&q| whole(q)).collect();
        let note_of = |q: usize| spans.iter().position(|(_, _, r)| r.start <= q && q + dl <= r.end);
        let overlaps = |q: usize| spans.iter().any(|(_, _, r)| crosses(r, &(q..q + dl)));
        let placed = caret.and_then(|c| c.checked_sub(nl)).filter(|q| places.contains(q));
        let p = match placed {
            Some(q) => q,
            None => {
                // No caret to tell: keep the edit only if it leaves the endnote the same wherever it was. Places alike in
                // the frame can differ in the endnote, where a space the frame shows may be a return.
                let Some(&q) = places.last() else { return Ok(()) };
                if places.len() > MOST_PLACES {
                    return Err(PLACE_OPEN.into());
                }
                let Some(n) = note_of(q) else {
                    return if places.iter().any(|&o| note_of(o).is_some() || overlaps(o)) { Err(PLACE_OPEN.into()) } else { Ok(()) };
                };
                let (owner, id, r) = &spans[n];
                let Some(stored) = before.stories.get(owner).and_then(|st| st.endnote(*id)).map(|e| &e.text.text) else {
                    return Ok(());
                };
                let after = |o: usize| {
                    let rel = o - r.start;
                    stored.get(..rel).zip(stored.get(rel + dl..)).map(|(a, b)| format!("{a}{}{b}", &cur.text[o..o + nl]))
                };
                let want = after(q);
                if want.is_none() || places.iter().any(|&o| note_of(o) != Some(n) || after(o) != want) {
                    return Err(PLACE_OPEN.into());
                }
                q
            }
        };
        let (old_end, new_end) = (p + dl, p + nl);
        let Some((owner, id, r)) = note_of(p).map(|i| spans[i].clone()) else {
            return if overlaps(p) { Err(CROSSES.into()) } else { Ok(()) };
        };
        if cur.text[p..new_end].contains(MARKS) {
            return Ok(());
        }
        // The endnote's text around the edit, before and after it: where its formats changed (Track Changes marking
        // replaced text deleted), the endnote takes the new ones.
        let tail = r.end - old_end;
        let restyled: Vec<(usize, Vec<(std::ops::Range<usize>, CharFormat)>)> =
            [(r.start..p, r.start..p, 0), (old_end..r.end, new_end..new_end + tail, p - r.start + nl)]
                .into_iter()
                .filter_map(|(was, now, at)| {
                    let runs = runs_in(cur, now);
                    (runs != runs_in(old, was)).then_some((at, runs))
                })
                .collect();
        let (from, to) = (p - r.start, old_end - r.start);
        let Some(stored) = before.stories.get(&owner).and_then(|st| st.endnote(id)).and_then(|e| e.text.text.get(from..to)) else { return Ok(()) };
        let mut new = pieces(cur, p..new_end);
        // Where the changed stretch holds a return the frame shows as a space: with the caret there, the edit was made
        // on it; without, a change of the same length keeps each return the frame still shows as a space, and any other
        // is refused rather than guess where the returns go.
        if stored != &old.text[p..old_end] && placed.is_none() {
            if dl != nl {
                return Err(TAKES_RETURN.into());
            }
            keep_returns(&mut new, stored);
        }
        let Some(note) = self.story_mut(owner).and_then(|st| st.endnote_mut(id)) else { return Ok(()) };
        if note.text.len() != r.len() {
            return Err(PLACE_OPEN.into());
        }
        replace_with(&mut note.text, from..to, new);
        for (at, runs) in restyled {
            for (x, f) in runs {
                note.text.format_chars(at + x.start..at + x.end, |c| *c = f.clone());
            }
        }
        Ok(())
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

    /// Bring the endnote frame's story up to date with the endnotes (after any edit).
    pub fn sync_endnote_story(&mut self) {
        let Some(sid) = self.endnote_story else { return };
        let Some(cur) = self.stories.get(&sid) else {
            self.endnote_story = None;
            return;
        };
        let fresh = self.endnote_text(sid);
        if cur.text == fresh.text && cur.paras == fresh.paras && cur.chars == fresh.chars {
            return;
        }
        let Some(st) = self.stories.get_mut(&sid) else { return };
        let st = Arc::make_mut(st);
        let (frames, rev) = (std::mem::take(&mut st.frames), st.rev);
        *st = Story { frames, rev: rev.wrapping_add(1), ..fresh };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Building an endnote once from many replacements leaves it as making them one at a time does: runs, paragraph
    /// formats, a return taken out and a return brought in alike.
    #[test]
    fn rebuilding_once_matches_replacing_one_at_a_time() {
        let para = |style: &str| ParaFormat { style: style.into(), ..Default::default() };
        let cf = |style: &str| CharFormat { style: style.into(), ..Default::default() };
        let mut text = Story::with_text(StoryId(0), "aXbold aXa\nsecond aXa\nthird", para("P1"));
        text.paras[1] = para("P2");
        text.paras[2] = para("P3");
        text.format_chars(2..6, |f| *f = cf("B"));
        let x = |at: usize| (at..at + 1, vec![("YY".to_owned(), cf("N"))]);
        let replacements = vec![
            x(1),
            (3..5, vec![("o".to_owned(), cf("N"))]),
            x(8),
            // The first paragraph's return, taken out (rejecting a typed return).
            (10..11, vec![]),
            // A return brought in (a change to "^p"), in the paragraph after the joined one.
            (13..14, vec![("\n".to_owned(), cf("N"))]),
            x(18),
            // A return changed for one.
            (21..22, vec![("\n".to_owned(), cf("N"))]),
        ];
        let mut one_by_one = text.clone();
        for (was, new) in replacements.iter().rev().cloned() {
            replace_with(&mut one_by_one, was, new);
        }
        same(rebuild_with(&text, replacements), &one_by_one);
        // Every character replaced with nothing ("cat" changed to ""): the empty endnote keeps a run, in its format.
        let mut cat = Story::with_text(StoryId(0), "cat", para("P1"));
        cat.format_chars(0..3, |f| *f = cf("B"));
        let mut one_by_one = cat.clone();
        replace_with(&mut one_by_one, 0..3, Vec::new());
        let once = rebuild_with(&cat, vec![(0..3, Vec::new())]);
        assert_eq!(once.check(), Ok(()));
        assert_eq!(once.char_format_at(0).style, "B");
        same(once, &one_by_one);
    }

    fn same(once: Story, one_by_one: &Story) {
        assert_eq!(once.text, one_by_one.text);
        assert_eq!(once.paras, one_by_one.paras);
        assert_eq!(once.chars, one_by_one.chars);
    }
}
