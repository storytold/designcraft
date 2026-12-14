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

/// The pieces of `old` that became pieces of `new` (byte ranges in each, in order), around the longest run of characters
/// the two keep in common; `None` when the texts are too long to compare that way.
fn changed_pieces(old: &str, new: &str) -> Option<Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>> {
    let (a, b): (Vec<(usize, char)>, Vec<(usize, char)>) = (old.char_indices().collect(), new.char_indices().collect());
    let (n, m) = (a.len(), b.len());
    // The common run is at most min(n, m) long, which this bound keeps within a u16.
    if (n + 1).checked_mul(m + 1)? > 1 << 22 {
        return None;
    }
    // keep[i * (m + 1) + j]: how many characters old[i..] and new[j..] keep in common.
    let w = m + 1;
    let mut keep = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            keep[i * w + j] = if a[i].1 == b[j].1 { keep[(i + 1) * w + j + 1] + 1 } else { keep[(i + 1) * w + j].max(keep[i * w + j + 1]) };
        }
    }
    let at_a = |i: usize| a.get(i).map_or(old.len(), |c| c.0);
    let at_b = |j: usize| b.get(j).map_or(new.len(), |c| c.0);
    let (mut i, mut j, mut open, mut out) = (0, 0, None, Vec::new());
    while i < n || j < m {
        if i < n && j < m && a[i].1 == b[j].1 && keep[i * w + j] == keep[(i + 1) * w + j + 1] + 1 {
            if let Some((si, sj)) = open.take() {
                out.push((at_a(si)..at_a(i), at_b(sj)..at_b(j)));
            }
            i += 1;
            j += 1;
        } else {
            open.get_or_insert((i, j));
            if j < m && (i == n || keep[i * w + j + 1] >= keep[(i + 1) * w + j]) {
                j += 1;
            } else {
                i += 1;
            }
        }
    }
    if let Some((si, sj)) = open {
        out.push((at_a(si)..old.len(), at_b(sj)..new.len()));
    }
    Some(out)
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

    /// Text typed, deleted or pasted in the endnote frame since `before` goes into the endnote it was in, so rebuilding
    /// the frame ([`Self::sync_endnote_story`]) keeps it (#3525). The endnotes stay the source: only an edit within one
    /// endnote's text, in a frame that listed the endnotes as they were, is kept. The numbers, separators and heading are
    /// generated, so an edit to them is dropped by the rebuild, as is text holding notes, anchored objects or other
    /// marks an endnote can't hold. An endnote's paragraphs show as one line in the frame (each return as a space of the
    /// same length), so positions in the frame are positions in the endnote.
    ///
    /// Comparing the texts can leave the edit's place open when text repeats: deleting a generated "1\t" just before an
    /// endnote that starts with "1\t" reads the same as deleting the endnote's own. `caret`, the caret in the endnote
    /// frame after the edit (it ends the new text), says which; without it the edit is kept only when every place it
    /// could have been is inside one endnote. Formats changed on the endnote's text around the edit (a deletion marked
    /// by Track Changes, while the typing replacing it is inserted) go into the endnote with the edit.
    pub fn keep_endnote_frame_text(&mut self, before: &crate::Document, caret: Option<usize>) {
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
        let Some(sid) = self.endnote_story else { return };
        let (Some(cur), Some(old)) = (self.stories.get(&sid), before.stories.get(&sid)) else { return };
        if Arc::ptr_eq(cur, old) || cur.text == old.text {
            return;
        }
        let (listed, spans) = before.endnote_text_spans(sid);
        if listed.text != old.text {
            return;
        }
        // An edit that changed endnote text itself (Accept All, `endnote.edit`) changes the frame only through it:
        // that is not typing in the frame, and taking it again would apply it twice.
        let notes_changed = self.stories.iter().any(|(id, st)| {
            let was = before.stories.get(id).map_or(&[][..], |b| &b.endnotes[..]);
            st.endnotes.len() != was.len() || st.endnotes.iter().zip(was).any(|(n, w)| !Arc::ptr_eq(n, w) && n.text.text != w.text.text)
        });
        if notes_changed {
            return;
        }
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
        let p = match caret.and_then(|c| c.checked_sub(nl)).filter(|q| places.contains(q)) {
            Some(q) => q,
            None => {
                // No caret to tell (Find/Change leaves its text selected): keep the edit only if it leaves the endnote
                // the same wherever it was. Places alike in the frame can differ in the endnote, where a space the
                // frame shows may be a return: then the edit is dropped rather than risk the wrong one.
                let Some(&q) = places.last() else { return };
                let Some(n) = note_of(q) else { return };
                let (owner, id, r) = &spans[n];
                let Some(stored) = before.stories.get(owner).and_then(|st| st.endnote(*id)).map(|e| &e.text.text) else {
                    return;
                };
                let after = |o: usize| {
                    let rel = o - r.start;
                    stored.get(..rel).zip(stored.get(rel + dl..)).map(|(a, b)| format!("{a}{}{b}", &cur.text[o..o + nl]))
                };
                let want = after(q);
                if want.is_none() || places.iter().any(|&o| note_of(o) != Some(n) || after(o) != want) {
                    return;
                }
                q
            }
        };
        let (old_end, new_end) = (p + dl, p + nl);
        let Some((owner, id, r)) = note_of(p).map(|i| spans[i].clone()) else { return };
        if cur.text[p..new_end].contains(MARKS) {
            return;
        }
        // The endnote's text around the edit, before and after it: where its formats changed (Track Changes marking
        // replaced text deleted), the endnote takes the new ones. So does the changed stretch itself, for the text it
        // keeps between changed pieces (Find/Change formatting a whole replacement whose letters partly stay): once the
        // pieces are in, it lines up with the frame byte for byte, a return with the space shown for it, and taking
        // formats changes no text.
        let runs_in = |st: &Story, x: std::ops::Range<usize>| -> Vec<(std::ops::Range<usize>, CharFormat)> {
            st.runs()
                .filter_map(|(y, f)| {
                    let (u, v) = (y.start.max(x.start), y.end.min(x.end));
                    (u < v).then(|| (u - x.start..v - x.start, f.clone()))
                })
                .collect()
        };
        let tail = r.end - old_end;
        let restyled: Vec<(usize, Vec<(std::ops::Range<usize>, CharFormat)>)> =
            [(r.start..p, r.start..p, 0), (p..old_end, p..new_end, p - r.start), (old_end..r.end, new_end..new_end + tail, p - r.start + nl)]
                .into_iter()
                .filter_map(|(was, now, at)| {
                    let runs = runs_in(cur, now);
                    (runs != runs_in(old, was)).then_some((at, runs))
                })
                .collect();
        // The new text of `x` (frame positions) with its formats, as typed.
        let pieces = |x: std::ops::Range<usize>| -> Vec<(String, CharFormat)> {
            cur.runs()
                .filter_map(|(y, f)| {
                    let (u, v) = (y.start.max(x.start), y.end.min(x.end));
                    (u < v).then(|| (cur.text[u..v].to_owned(), f.clone()))
                })
                .collect()
        };
        let (from, to) = (p - r.start, old_end - r.start);
        // The changed stretch can hold more than one edit (Find/Change replaces each match): where it also holds text
        // the frame shows differently from the endnote (a return shown as a space), only the pieces that changed are
        // replaced, and the endnote keeps its own text between them.
        let hunks = if before.stories.get(&owner).and_then(|st| st.endnote(id)).and_then(|e| e.text.text.get(from..to)) == Some(&old.text[p..old_end])
        {
            vec![(0..dl, 0..nl)]
        } else {
            match changed_pieces(&old.text[p..old_end], &cur.text[p..new_end]) {
                Some(h) => h,
                None => return,
            }
        };
        let hunks: Vec<(std::ops::Range<usize>, Vec<(String, CharFormat)>)> =
            hunks.into_iter().map(|(was, now)| (was, pieces(p + now.start..p + now.end))).collect();
        let Some(note) = self.story_mut(owner).and_then(|st| st.endnote_mut(id)) else { return };
        if note.text.len() != r.len() {
            return;
        }
        // Last first, so the earlier pieces' positions hold.
        for (was, new) in hunks.into_iter().rev() {
            note.text.delete(from + was.start..from + was.end);
            let mut at = from + was.start;
            for (t, f) in new {
                note.text.insert_with(at, &t, f);
                at += t.len();
            }
        }
        for (at, runs) in restyled {
            for (x, f) in runs {
                note.text.format_chars(at + x.start..at + x.end, |c| *c = f.clone());
            }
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
