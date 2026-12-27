//! Making the edits of a Change in one text.
//!
//! The text goes in and out here in whatever order is quick and keeps every table alone in its
//! paragraph; [`Paragraphs`] says what the paragraphs are afterwards. A marker the replacement
//! keeps (a note, an object, a table) stays where it is, and only the text around it is replaced:
//! deleting the marker would delete what it stands for. Matches that touch are replaced together,
//! so a Change of every character of a long text is one replacement.

use std::ops::Range;

use designcraft_compose::grep::Kept;
use designcraft_doc::{CharFormat, Story, TABLE_ANCHOR, is_break_char};

use super::paragraphs::Paragraphs;
use crate::Result;
use crate::cmd::{bad, edit::anchored_table_ids};

/// A formatted clipboard copy going into a story, and the ids of the tables its copies got there.
pub(super) struct ClipIn<'a> {
    pub copy: &'a Story,
    pub tables: std::collections::HashSet<u64>,
}

/// One match and what replaces it.
pub(super) struct Edit {
    /// The match, in the story as found.
    pub range: Range<usize>,
    pub text: String,
    /// Increasing offsets in `text` where a formatted clipboard copy goes.
    pub clip_at: Vec<usize>,
    /// The markers `text` keeps from the match, both offsets increasing.
    pub kept: Vec<Kept>,
    /// Not a match: a return [`make`] puts in.
    pub added: bool,
}

/// What stands around an edit's text once every edit is made.
pub(super) struct Placed {
    pub prev: Option<char>,
    next: Option<char>,
    /// By itself it would end in a return for a table, but the text of a later edit begins with one.
    pub shares_return: bool,
    /// Its text got a return that keeps a table alone in its paragraph.
    returned: bool,
}

/// `new` with each column, frame or page break ending its paragraph (story.rs contract), and the
/// clipboard offsets `clip_at` and kept markers `kept` moved with the text after them. A
/// formatted clipboard copy goes in at each offset, so a break just before one is not directly
/// before the `\n` after it.
fn end_paragraphs(new: &str, next: Option<char>, clip_at: &mut [usize], kept: &mut [Kept]) -> String {
    let mut out = String::with_capacity(new.len() + 1);
    let mut added = Vec::new();
    let mut chars = new.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        out.push(c);
        let after = i + c.len_utf8();
        if is_break_char(c) && (clip_at.contains(&after) || chars.peek().map(|&(_, n)| n).or(next) != Some('\n')) {
            out.push('\n');
            added.push(after);
        }
    }
    for o in clip_at.iter_mut().chain(kept.iter_mut().map(|k| &mut k.at)) {
        *o += added.iter().filter(|&&a| a <= *o).count();
    }
    out
}

fn found_after(text: &str, at: usize) -> Option<char> {
    text.get(at..).and_then(|t| t.chars().next())
}

fn apart(a: Option<char>, b: Option<char>) -> bool {
    a.zip(b).is_some_and(|(a, b)| (a == TABLE_ANCHOR && b != '\n') || (b == TABLE_ANCHOR && a != '\n'))
}

/// Would deleting this one return make `place` put it straight back?
pub(super) fn protected_return(text: &str, range: &Range<usize>, out: &designcraft_compose::grep::Expanded) -> bool {
    out.text.is_empty()
        && out.clip_at.is_empty()
        && text.get(range.clone()) == Some("\n")
        && apart(text[..range.start].chars().next_back(), found_after(text, range.end))
}

/// Finish the text of the sorted `edits` of `text`: a paragraph return ends the paragraph after a
/// break, and stands between each table anchor and anything that comes next to it: new text, a
/// formatted clipboard copy (`clip`) or story text. That covers the anchors the edits keep, the ones
/// beside them and the ones at the ends of a copy. A table anchor is alone in its paragraph, and
/// typing next to one starts a paragraph the same way. What comes next to it is what stands there
/// once every edit is made, so two edits that meet at a table put no paragraph in between. A return
/// between a copy and the text before it goes before the copy.
fn place(text: &str, edits: &mut [Edit], clip: Option<&str>) -> Vec<Placed> {
    let (clip_first, clip_last) = clip.map_or((None, None), |c| (c.chars().next(), c.chars().next_back()));
    let mut placed: Vec<Placed> = Vec::with_capacity(edits.len());
    let (mut start, mut first) = (usize::MAX, None);
    for e in edits.iter_mut().rev() {
        let next = if e.range.end == start { first } else { found_after(text, e.range.end) };
        if e.text.contains(is_break_char) {
            e.text = end_paragraphs(&e.text, next, &mut e.clip_at, &mut e.kept);
        }
        let copy = clip_first.filter(|_| e.clip_at.first() == Some(&0));
        (start, first) = (e.range.start, copy.or_else(|| e.text.chars().next()).or(next));
        placed.push(Placed { prev: None, next, shares_return: false, returned: false });
    }
    placed.reverse();
    let (mut end, mut last) = (usize::MAX, None);
    for (e, placed) in edits.iter_mut().zip(&mut placed) {
        if e.range.start != end {
            last = text.get(..e.range.start).and_then(|t| t.chars().next_back());
        }
        (placed.prev, end) = (last, e.range.end);
        let mut out = String::with_capacity(e.text.len() + 2);
        let mut clips = e.clip_at.iter_mut().peekable();
        let mut kept = e.kept.iter_mut().peekable();
        // Each character with its offset, then the end, where a copy may go too.
        for (i, c) in e.text.char_indices().map(|(i, c)| (i, Some(c))).chain([(e.text.len(), None)]) {
            while let Some(at) = clips.next_if(|at| **at == i) {
                if apart(last, clip_first) {
                    out.push('\n');
                }
                *at = out.len();
                last = clip_last.or(last);
            }
            // At the end, only when the text as found asks for it too: otherwise the edit that
            // touches this one starts with it, as when that match is changed by itself.
            if apart(last, c.or(placed.next)) && (c.is_some() || apart(last, found_after(text, e.range.end))) {
                out.push('\n');
                last = Some('\n');
            }
            let Some(c) = c else { break };
            if let Some(k) = kept.next_if(|k| k.at == i) {
                k.at = out.len();
            }
            out.push(c);
            last = Some(c);
        }
        placed.shares_return = placed.next == Some('\n') && apart(last, found_after(text, e.range.end));
        placed.returned = out.len() > e.text.len();
        e.text = out;
    }
    placed
}

/// Add an edit that puts a return before each table that the others, their text finished, join to
/// the paragraph of another one. [`place`] sees to the tables an edit touches; these have text of
/// the story between them and the edit, as a table has when the return beside it is deleted.
fn part_tables(st: &Story, edits: &mut Vec<Edit>, placed: &mut Vec<Placed>, clip: Option<&str>) {
    if st.tables.len() < 2 {
        return;
    }
    let mut found: Vec<(usize, usize)> = Vec::new();
    // A table stands before this place in its paragraph.
    let mut open = false;
    let mut at = 0;
    for (k, next) in (0..=edits.len()).zip(edits.iter().map(Some).chain([None])) {
        let gap = st.text.get(at..next.map_or(st.len(), |e| e.range.start)).unwrap_or_default();
        let first = gap.find([TABLE_ANCHOR, '\n']).filter(|&i| gap.get(i..).is_some_and(|t| t.starts_with(TABLE_ANCHOR)));
        if let Some(i) = first.filter(|_| open && k > 0) {
            found.push((k, at + i));
        }
        let Some(e) = next else { break };
        open = match gap.rsplit_once('\n') {
            Some((_, line)) => line.contains(TABLE_ANCHOR),
            None => open || gap.contains(TABLE_ANCHOR),
        };
        let returns = e.text.contains('\n') || (!e.clip_at.is_empty() && clip.is_some_and(|c| c.contains('\n')));
        open &= !returns;
        at = e.range.end;
    }
    for (k, at) in found.into_iter().rev() {
        edits.insert(k, Edit { range: at..at, text: "\n".into(), clip_at: Vec::new(), kept: Vec::new(), added: true });
        let prev = st.text.get(..at).and_then(|t| t.chars().next_back());
        placed.insert(k, Placed { prev, next: Some(TABLE_ANCHOR), shares_return: false, returned: false });
    }
}

/// The formats the text of an edit takes (ranges of its text): the format of the match's first
/// character. With `trim` (beside a table or over one) and between kept markers, the characters the
/// match and the text begin and end with keep their own, and the rest takes the format of the first
/// character that differs. The last return keeps its own, as the paragraph after it does.
fn formats(st: &Story, e: &Edit, trim: bool) -> Vec<(Range<usize>, CharFormat)> {
    let mut out: Vec<(Range<usize>, CharFormat)> = Vec::new();
    let of = |old: &Range<usize>| if old.is_empty() { st.insert_format_at(old.start) } else { st.format_after(old.start) }.clone();
    let (mut a, mut n) = (e.range.start, 0);
    let markers = e.kept.iter().map(|k| (k.from, k.at, st.text.get(k.from..).and_then(|t| t.chars().next()).map_or(0, char::len_utf8)));
    for (old_end, new_end, len) in markers.chain([(e.range.end, e.text.len(), 0)]) {
        let (old, new) = (a..old_end, n..new_end);
        (a, n) = (old_end + len, new_end + len);
        let (Some(was), Some(now)) = (st.text.get(old.clone()), e.text.get(new.clone())) else { continue };
        if now.is_empty() {
            continue;
        }
        if !trim && e.kept.is_empty() {
            out.push((new, of(&old)));
            continue;
        }
        let same = |pairs: &mut dyn Iterator<Item = (char, char)>| pairs.take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum::<usize>();
        let pre = same(&mut was.chars().zip(now.chars()));
        let (was, now) = (was.get(pre..).unwrap_or_default(), now.get(pre..).unwrap_or_default());
        let suf = same(&mut was.chars().rev().zip(now.chars().rev()));
        let own = |old: Range<usize>, new: usize, out: &mut Vec<_>| {
            for (r, f) in st.runs() {
                let (s, e) = (r.start.max(old.start), r.end.min(old.end));
                if s < e {
                    out.push((new + s - old.start..new + e - old.start, f.clone()));
                }
            }
        };
        own(old.start..old.start + pre, new.start, &mut out);
        if now.len() > suf {
            out.push((new.start + pre..new.end - suf, of(&(old.start + pre..old.end - suf))));
        }
        own(old.end - suf..old.end, new.end - suf, &mut out);
    }
    let was = st.text.get(e.range.clone()).and_then(|t| t.rfind('\n'));
    if let Some((was, now)) = was.zip(e.text.rfind('\n'))
        && let Some(i) = out.iter().position(|(r, _)| r.contains(&now))
    {
        let own = st.format_after(e.range.start + was).clone();
        let (r, f) = out.remove(i);
        let parts = [(r.start..now, f.clone()), (now..now + 1, own), (now + 1..r.end, f)];
        out.splice(i..i, parts.into_iter().filter(|(r, _)| !r.is_empty()));
    }
    out
}

/// Replace `old` of `st` with `text` and a copy of `clip` at each of `clip_at` (offsets in
/// `text`). `formats` covers `text`.
fn replace_piece(
    st: &mut Story,
    old: Range<usize>,
    text: &str,
    formats: &[(Range<usize>, CharFormat)],
    clip_at: &[usize],
    clip: Option<&mut ClipIn<'_>>,
) {
    // Two tables must not share a paragraph, or the story puts a return of its own between them:
    // where that would happen, the old text goes last. Elsewhere it goes first; it may be a table itself.
    let has_table = |line: Option<&str>| line.is_some_and(|l| l.contains(TABLE_ANCHOR));
    let between_tables = st.text.get(old.clone()).is_some_and(|t| t.contains('\n'))
        && has_table(st.text.get(..old.start).and_then(|t| t.rsplit('\n').next()))
        && has_table(st.text.get(old.end..).and_then(|t| t.split('\n').next()));
    if !between_tables {
        st.delete(old.clone());
    }
    let len = st.len();
    if let Some((_, first)) = formats.first() {
        st.insert_with(old.start, text, first.clone());
        for (r, f) in formats.iter().skip(1) {
            st.format_chars(old.start + r.start..old.start + r.end, |have| *have = f.clone());
        }
    }
    if let Some(clip) = clip.filter(|_| !clip_at.is_empty()) {
        // Taken after the delete, which may free the id of a table.
        let before = anchored_table_ids(st);
        for &at in clip_at.iter().rev() {
            st.insert_story(old.start + at, clip.copy);
        }
        clip.tables.extend(anchored_table_ids(st).difference(&before).copied());
    }
    if between_tables {
        let put_in = st.len() - len;
        st.delete(old.start + put_in..old.end + put_in);
    }
}

/// Replace the text of touching `edits` in `st`, whose text up to their end is as found, with
/// theirs and a copy of `clip` at each of their `clip_at`.
fn replace_run(st: &mut Story, edits: &[Edit], placed: &[Placed], mut clip: Option<&mut ClipIn<'_>>) -> Result<()> {
    let moved = || bad("find.change", "a marker the change keeps is no longer where it was found");
    let table = |c: Option<char>| c == Some(TABLE_ANCHOR);
    let (Some(start), Some(end)) = (edits.first().map(|e| e.range.start), edits.last().map(|e| e.range.end)) else { return Ok(()) };
    let mut text = String::with_capacity(edits.iter().map(|e| e.text.len()).sum());
    let mut clips: Vec<usize> = Vec::new();
    // Each kept marker: its offset in the story, in `text`, and its length.
    let mut markers: Vec<(usize, usize, usize)> = Vec::new();
    let mut formatted: Vec<(Range<usize>, CharFormat)> = Vec::new();
    for (e, placed) in edits.iter().zip(placed) {
        let at = text.len();
        clips.extend(e.clip_at.iter().map(|c| at + c));
        for k in &e.kept {
            let c = st.text.get(k.from..e.range.end).and_then(|t| t.chars().next()).ok_or_else(moved)?;
            if k.from < e.range.start || !e.text.get(k.at..).is_some_and(|t| t.starts_with(c)) {
                return Err(moved());
            }
            markers.push((k.from, at + k.at, c.len_utf8()));
        }
        let was = st.text.get(..e.range.end).ok_or_else(moved)?;
        let beside_table = table(placed.prev)
            || table(placed.next)
            || was.get(..e.range.start).is_some_and(|t| t.ends_with(TABLE_ANCHOR))
            || was.get(e.range.start..).is_some_and(|t| t.contains(TABLE_ANCHOR));
        for (r, f) in formats(st, e, beside_table) {
            let r = at + r.start..at + r.end;
            // Equal formats side by side are one, so a run of many short matches stays quick.
            match formatted.last_mut() {
                Some((last, same)) if last.end == r.start && *same == f => last.end = r.end,
                _ => formatted.push((r, f)),
            }
        }
        text.push_str(&e.text);
    }
    // Back to front, so the offsets in the text as found stay right.
    let (mut old_end, mut new_end) = (end, text.len());
    let (mut formatted, mut clips) = (formatted.as_slice(), clips.as_slice());
    for (old, new, len) in [(start, 0, 0)].into_iter().chain(markers).rev() {
        let (was, now) = (old + len..old_end, new + len..new_end);
        let here;
        (clips, here) = clips.split_at(clips.partition_point(|&at| at < now.start));
        let from = formatted.partition_point(|(r, _)| r.end <= now.start);
        let own: Vec<_> = formatted
            .get(from..)
            .unwrap_or_default()
            .iter()
            .filter(|(r, _)| r.start < now.end)
            .map(|(r, f)| (r.start.max(now.start) - now.start..r.end.min(now.end) - now.start, f.clone()))
            .collect();
        // The piece's first format may reach into the one before it.
        formatted = formatted.get(..(from + 1).min(formatted.len())).unwrap_or_default();
        let here: Vec<usize> = here.iter().map(|at| at - now.start).collect();
        replace_piece(st, was, text.get(now).ok_or_else(moved)?, &own, &here, clip.as_deref_mut());
        (old_end, new_end) = (old, new);
    }
    Ok(())
}

/// Make the sorted `edits` in `st`, with a copy of `clip` at each of their `clip_at`. A marker of a
/// match that isn't kept goes with what it carries, as [`Story::delete`] removes it. `formatted`:
/// the Change also formats the new text, so a match whose text stays the same is still changed.
/// The returns that part two tables ([`part_tables`]) are put in `edits` too. Returns the length
/// each edit's text has in `st`, its copies included; `None` for a match left as it was, because
/// all that would go is a return that gives a table its paragraph.
pub(super) fn make(st: &mut Story, edits: &mut Vec<Edit>, mut clip: Option<&mut ClipIn<'_>>, formatted: bool) -> Result<Vec<Option<usize>>> {
    if edits.is_empty() {
        return Ok(Vec::new());
    }
    let copy = clip.as_deref().map(|c| c.copy);
    let clip_text = copy.map(|c| c.text.as_str());
    let mut placed = place(&st.text, edits, clip_text);
    part_tables(st, edits, &mut placed, clip_text);
    let paragraphs = Paragraphs::after(st, edits, &placed, copy);
    let copy_len = copy.map_or(0, Story::len);
    let len = |(e, placed): (&Edit, &Placed)| {
        let same = placed.returned && !formatted && e.clip_at.is_empty() && st.text.get(e.range.clone()) == Some(e.text.as_str());
        (!same).then_some(e.text.len() + e.clip_at.len() * copy_len)
    };
    let lens = edits.iter().zip(&placed).map(len).collect();
    let mut placed = placed.as_slice();
    for run in edits.chunk_by(|a, b| a.range.end == b.range.start).rev() {
        let here;
        (placed, here) = placed.split_at(placed.len().saturating_sub(run.len()));
        replace_run(st, run, here, clip.as_deref_mut())?;
    }
    if !paragraphs.apply(st, clip.as_deref()) {
        return Err(bad("find.change", "the changed text has other paragraphs than it should"));
    }
    Ok(lens)
}
