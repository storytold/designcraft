//! Which old paragraph each paragraph takes its format and caption flag from when a Change is made.
//!
//! This is worked out from the story as found, before its text is edited: an edit joins and splits
//! paragraphs in ways that depend on its steps, not on what the match and its replacement say. The
//! matches are gone through first to last, each on what the ones before it leave, so Change All
//! gives what one Change after another gives.

use std::borrow::Cow;
use std::collections::HashSet;

use designcraft_doc::{CaptionPosition, ParaFormat, Story, TABLE_ANCHOR};

use super::edits::{ClipIn, Edit, Placed};

/// A paragraph of the text once the Change is made.
#[derive(Clone, Copy)]
struct Para {
    like: Like,
    /// The table it is a caption of. A copied table's caption isn't noted here.
    caption: Option<u64>,
    /// It holds a table, or did when the match was found.
    table: bool,
}

/// The paragraph a format comes from: one of the story as found, or of the clipboard copy.
#[derive(Clone, Copy)]
enum Like {
    Old(usize),
    Copy(usize),
}

/// The paragraphs of a story once a Change is made in it.
pub(super) struct Paragraphs {
    old: Vec<ParaFormat>,
    new: Vec<Para>,
}

/// A match and its new text, or the part of them above, between or below the tables they keep.
struct Part<'a> {
    was: &'a str,
    now: &'a str,
    /// Offsets in `now` where a copy goes in.
    clip_at: Vec<usize>,
    /// The characters around it once it is made.
    prev: Option<char>,
    next: Option<char>,
}

fn returns(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

fn table(c: Option<char>) -> bool {
    c == Some(TABLE_ANCHOR)
}

/// The character beside a match is in the same paragraph.
fn text(c: Option<char>) -> bool {
    c.is_some_and(|c| c != '\n')
}

impl Paragraphs {
    /// The paragraphs of `st` once the sorted `edits`, their text as it goes in, are made with
    /// `copy` at each of their `clip_at`.
    pub fn after(st: &Story, edits: &[Edit], placed: &[Placed], copy: Option<&Story>) -> Self {
        let old = |i: usize| {
            let p = st.paras.get(i);
            Para { like: Like::Old(i), caption: p.and_then(|p| p.caption_of), table: p.is_some_and(|p| p.table.is_some()) }
        };
        let below: HashSet<u64> = st.tables.iter().filter(|(_, t)| t.options.caption_position == CaptionPosition::After).map(|(id, _)| *id).collect();
        let found = |from: usize, to: usize| st.text.get(from..to).unwrap_or_default();
        let mut new = vec![old(0)];
        // The old paragraph the last one of `new` ends in.
        let (mut at, mut i) = (0, 0);
        // A return that two touching edits share is counted for both, as when each is made by
        // itself. This is the empty paragraph in between: it goes once the other return stands.
        let mut spare: Option<usize> = None;
        for (k, (e, placed)) in edits.iter().zip(placed).enumerate() {
            for _ in 0..returns(found(at, e.range.start)) {
                i += 1;
                new.push(old(i));
            }
            let from = new.len() - 1;
            // What is joined with a table that stays is above it or below it, so the table parts the match.
            let (mut was, mut now, mut prev) = (e.range.start, 0, placed.prev.filter(|_| spare.is_none()));
            let puts_in = !e.text.is_empty() || !e.clip_at.is_empty();
            let shares = placed.shares_return && (puts_in || spare.is_none());
            let text = if shares { Cow::from(format!("{}\n", e.text)) } else { Cow::from(&e.text) };
            let mut clips = e.clip_at.iter().peekable();
            let kept = e.kept.iter().filter(|k| found(k.from, st.len()).starts_with(TABLE_ANCHOR)).map(|k| (k.from, k.at, Some(TABLE_ANCHOR)));
            for (was_end, now_end, next) in kept.chain([(e.range.end, text.len(), found(e.range.end, st.len()).chars().next())]) {
                let clip_at = std::iter::from_fn(|| clips.next_if(|at| **at <= now_end)).map(|at| at - now).collect();
                let part = Part { was: found(was, was_end), now: text.get(now..now_end).unwrap_or_default(), clip_at, prev, next };
                part.push(&mut new, |k| old(i + k), copy);
                i += returns(part.was);
                (was, now, prev) = (was_end + TABLE_ANCHOR.len_utf8(), now_end + TABLE_ANCHOR.len_utf8(), next);
            }
            let ends = edits.get(k + 1).is_none_or(|next| next.range.start != e.range.end);
            if let Some(at) = spare.filter(|_| puts_in || ends) {
                new.remove(at);
                spare = None;
            }
            if shares {
                spare = Some(new.len() - 1);
            }
            fill_captions(&mut new, from, old(i + 1).caption, &below);
            at = e.range.end;
        }
        for _ in 0..returns(found(at, st.len())) {
            i += 1;
            new.push(old(i));
        }
        Paragraphs { old: st.paras.clone(), new }
    }

    /// Give the paragraphs of `st`, whose text is changed, their formats and caption flags. `false`
    /// when they aren't as many as were worked out.
    pub fn apply(&self, st: &mut Story, clip: Option<&ClipIn<'_>>) -> bool {
        let format = |(p, now): (&Para, &ParaFormat)| {
            let like = match p.like {
                Like::Old(i) => self.old.get(i),
                Like::Copy(i) => clip.and_then(|c| c.copy.paras.get(i)),
            };
            // A copied table has an id of its own here, which its caption already names.
            let copied = now.caption_of.filter(|id| matches!(p.like, Like::Copy(_)) && clip.is_some_and(|c| c.tables.contains(id)));
            ParaFormat { caption_of: copied.or(p.caption), ..like.unwrap_or(now).clone() }
        };
        let formats: Vec<ParaFormat> = self.new.iter().zip(&st.paras).map(format).collect();
        let all = self.new.len() == st.paras.len();
        if all {
            st.set_para_formats(formats);
        }
        all
    }
}

impl Part<'_> {
    /// Put the paragraphs this becomes in `out`, whose last one is the paragraph it starts in.
    /// `old(k)` is the k-th paragraph after that one, as found.
    fn push(&self, out: &mut Vec<Para>, old: impl Fn(usize) -> Para, copy: Option<&Story>) {
        let Some(first) = out.pop() else { return };
        let (m, n) = (returns(self.was), returns(self.now));
        // A table keeps its own paragraph's format, whatever was joined to it before.
        let last = if m == 0 && !table(self.next) { first } else { old(m) };
        let (before, after) = (text(self.prev), text(self.next));
        // A match with text but no return is one paragraph's text, and so is what replaces it.
        let in_one = m == 0 && !self.was.is_empty();
        // Begins with a return like the match, which ends in text of the last paragraph.
        let last_goes_on = self.was.starts_with('\n') && self.now.starts_with('\n') && !self.was.ends_with('\n');
        let mut clips = self.clip_at.iter().peekable();
        let mut ends = self.now.match_indices('\n').map(|(at, _)| at);
        let mut above = first;
        for i in 0..=n {
            // With text of the first paragraph before it, or of the last one after it.
            let (keeps_first, keeps_last) = (i == 0 && before, i == n && after);
            let (from, caption) = if n == 0 && m > 0 {
                let caption = match (before, after) {
                    (true, _) => first.caption,
                    (_, true) => last.caption,
                    _ if !self.now.is_empty() => first.caption,
                    _ => first.caption.and(last.caption),
                };
                (if table(self.next) { last } else { first }, caption)
            } else if m == 0 {
                (if i == n { last } else { first }, first.caption.filter(|_| in_one || keeps_first || keeps_last || !(before || after)))
            } else if i == 0 {
                (first, first.caption)
            } else if i == n {
                (last, last.caption)
            } else if i < m {
                (old(i), old(i).caption)
            } else if last_goes_on {
                (last, last.caption.filter(|_| m == 1))
            } else {
                (if above.table { last } else { above }, None)
            };
            above = from;
            let end = ends.next().unwrap_or(self.now.len());
            let copies = std::iter::from_fn(|| clips.next_if(|at| **at <= end)).count();
            let copied: &[ParaFormat] = copy.filter(|_| copies > 0).map_or(&[], |c| &c.paras);
            // The copies split the paragraph after each of their returns.
            let each = copied.len().saturating_sub(1);
            for k in 0..=copies * each {
                let (starts, ends) = (k == 0, k == copies * each);
                let of_copy = if starts { 0 } else { (k - 1) % each + 1 };
                let beside_table = (starts && i == 0 && table(self.prev)) || (ends && i == n && table(self.next));
                let mut p = Para { like: from.like, caption, table: beside_table || copied.get(of_copy).is_some_and(|p| p.table.is_some()) };
                if each > 0 {
                    // Text that stays before or after a return of a copy isn't joined to the text on
                    // the other side: it keeps the flag of its own paragraph.
                    p.like = match (starts, ends) {
                        (true, _) if i == 0 => first.like,
                        (true, _) => from.like,
                        (_, true) if beside_table => last.like,
                        _ => Like::Copy(of_copy),
                    };
                    p.caption = match (starts, ends) {
                        (true, _) if keeps_first => first.caption,
                        (_, true) if keeps_last => last.caption,
                        _ => caption.filter(|_| in_one || !(keeps_first || keeps_last)),
                    };
                }
                out.push(p);
            }
        }
    }
}

/// Make every paragraph of `new` from `from` on that stands between a table and its caption caption
/// too. The ones before `from` and after the last, which is a caption of `after`, are as they should
/// be. `below`: the tables with their caption below.
fn fill_captions(new: &mut [Para], from: usize, after: Option<u64>, below: &HashSet<u64>) {
    fn fill<'a>(paras: impl Iterator<Item = &'a mut Para>, open: Option<u64>, towards_table: impl Fn(&u64) -> bool) {
        let mut open = open.filter(&towards_table);
        for p in paras {
            if p.table {
                open = None;
            } else if p.caption.is_some() {
                open = p.caption.filter(&towards_table);
            } else {
                p.caption = open;
            }
        }
    }
    let (done, new) = new.split_at_mut(from);
    fill(new.iter_mut().rev(), after, |id| below.contains(id));
    fill(new.iter_mut(), done.last().and_then(|p| p.caption), |id| !below.contains(id));
}
