//! Making the edits of a Change in one text.
//!
//! A paragraph return that is in both the match and its replacement is never deleted, so the
//! paragraphs around it keep their formats: deleting it would join them, and a return put back
//! copies the joined paragraph's format to both. Kept markers stay the same way. Only the text
//! between these is replaced.
//!
//! Matches that touch are one edit here. What one of them leaves next to the other then counts
//! once, as it will be, and a table's paragraph is not joined to its neighbour in between.

use std::ops::Range;

use designcraft_compose::grep::Kept;
use designcraft_doc::{CharFormat, Story, TABLE_ANCHOR, is_break_char};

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
}

/// Text replaced: a range of the story as found, and the length of what stands there now.
pub(super) type Change = (Range<usize>, usize);

/// What [`make`] did.
#[derive(Default)]
pub(super) struct Made {
    /// The length each edit's text has now, clipboard copies included; `None` for a match left as
    /// it was, because all that would go is a return that gives a table its paragraph.
    pub lens: Vec<Option<usize>>,
    /// Every piece of the story that was replaced, in order. The rest of the text is still there.
    pub changes: Vec<Change>,
}

/// The first of the sorted `edits` in the run of touching ones that ends with the last.
pub(super) fn touching(edits: &[Edit]) -> usize {
    let apart = edits.windows(2).rposition(|w| matches!(w, [a, b] if a.range.end != b.range.start));
    apart.map_or(0, |i| i + 1)
}

/// The edits of a run as one: `text` replaces the whole run.
struct Run {
    text: String,
    clip_at: Vec<usize>,
    kept: Vec<Kept>,
    parts: Vec<Part>,
}

/// One edit's share of a [`Run`].
struct Part {
    text: Range<usize>,
    clips: usize,
    /// A return was added to keep a table alone in its paragraph.
    returns: bool,
    /// The character before its text once the run is made.
    prev: Option<char>,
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

/// The touching `edits`, between the story characters `prev` and `next`, as one text, with a
/// paragraph return between each table anchor and anything that comes to stand next to it: new
/// text, a formatted clipboard copy (`clip`) or story text. That covers the anchors the edits
/// keep, the ones just outside the run and the ones at the ends of a copy. A table anchor is alone
/// in its paragraph, and typing next to one starts a paragraph the same way. A return between a
/// copy and the text before it goes before the copy.
fn join(edits: &mut [Edit], prev: Option<char>, next: Option<char>, clip: Option<&str>) -> Run {
    let apart =
        |a: Option<char>, b: Option<char>| a.zip(b).is_some_and(|(a, b)| (a == TABLE_ANCHOR && b != '\n') || (b == TABLE_ANCHOR && a != '\n'));
    let (clip_first, clip_last) = clip.map_or((None, None), |c| (c.chars().next(), c.chars().next_back()));
    let mut following = next;
    for e in edits.iter_mut().rev() {
        if e.text.contains(is_break_char) {
            e.text = end_paragraphs(&e.text, following, &mut e.clip_at, &mut e.kept);
        }
        let copy = clip_first.filter(|_| e.clip_at.first() == Some(&0));
        following = copy.or_else(|| e.text.chars().next()).or(following);
    }
    let size = edits.iter().map(|e| e.text.len()).sum::<usize>() + 2;
    let mut run = Run { text: String::with_capacity(size), clip_at: Vec::new(), kept: Vec::new(), parts: Vec::with_capacity(edits.len()) };
    let mut last = prev;
    for e in edits.iter() {
        let (start, before) = (run.text.len(), last);
        let mut clips = e.clip_at.iter().peekable();
        let mut kept = e.kept.iter().peekable();
        // Each character with its offset, then the end, where a copy may go too.
        for (i, c) in e.text.char_indices().map(|(i, c)| (i, Some(c))).chain([(e.text.len(), None)]) {
            while clips.next_if(|at| **at == i).is_some() {
                if apart(last, clip_first) {
                    run.text.push('\n');
                }
                run.clip_at.push(run.text.len());
                last = clip_last.or(last);
            }
            let Some(c) = c else { break };
            if apart(last, Some(c)) {
                run.text.push('\n');
            }
            if let Some(k) = kept.next_if(|k| k.at == i) {
                run.kept.push(Kept { at: run.text.len(), from: k.from });
            }
            run.text.push(c);
            last = Some(c);
        }
        let returns = run.text.len() - start > e.text.len();
        run.parts.push(Part { text: start..run.text.len(), clips: e.clip_at.len(), returns, prev: before });
    }
    if apart(last, next)
        && let Some(part) = run.parts.last_mut()
    {
        run.text.push('\n');
        (part.text.end, part.returns) = (run.text.len(), true);
    }
    run
}

/// A character both texts have, which stays where it is: its offset in the story and in the new
/// text, and its length.
#[derive(Clone, Copy)]
struct Fixed {
    old: usize,
    new: usize,
    len: usize,
}

/// The returns of `was` (from `old` in the story) that stay, each with the one of `now` (from
/// `new` in the run's text) it stands for: paired from the end, so the text after the match keeps
/// the return in front of it. When `now` has more of them and both begin with one after a table
/// (`after_table`), those two are a pair: the text that follows stands in the paragraph below the
/// table, not in the table's own.
fn returns_kept(was: &str, old: usize, now: &str, new: usize, after_table: bool) -> Vec<Fixed> {
    let (olds, news) = (was.matches('\n').count(), now.matches('\n').count());
    let mut out: Vec<Fixed> = Vec::new();
    if olds == 0 || news == 0 {
        return out;
    }
    let first = after_table && news > olds && was.starts_with('\n') && now.starts_with('\n');
    let pairs = was.rmatch_indices('\n').zip(now.rmatch_indices('\n')).take(olds - usize::from(first));
    out.extend(pairs.map(|((a, _), (b, _))| Fixed { old: old + a, new: new + b, len: 1 }));
    if first {
        out.push(Fixed { old, new, len: 1 });
    }
    out.reverse();
    out
}

/// The formats the text of one edit takes (ranges of `text`, the edit's text): the format of the
/// match's first character. With `trim` (beside a table or over one, and between kept markers)
/// the characters the match and the text begin and end with keep their own, and the rest takes the
/// format of the first character that differs.
fn formats(st: &Story, range: &Range<usize>, text: &str, kept: &[Fixed], trim: bool) -> Vec<(Range<usize>, CharFormat)> {
    let mut out = Vec::new();
    let of = |old: &Range<usize>| if old.is_empty() { st.insert_format_at(old.start) } else { st.format_after(old.start) }.clone();
    let (mut a, mut n) = (range.start, 0);
    for end in kept.iter().copied().chain([Fixed { old: range.end, new: text.len(), len: 0 }]) {
        let (old, new) = (a..end.old, n..end.new);
        (a, n) = (end.old + end.len, end.new + end.len);
        let (Some(was), Some(now)) = (st.text.get(old.clone()), text.get(new.clone())) else { continue };
        if now.is_empty() {
            continue;
        }
        if !trim {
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
    out
}

/// [`Story::delete`], except that a paragraph joined from a caption's and another, with nothing of
/// either left in it, is no caption: what goes in there may be the other one's text again.
fn delete(st: &mut Story, range: Range<usize>) {
    let (first, last) = (st.para_at(range.start), st.para_at(range.end));
    let caption = |st: &Story, i: usize| st.paras.get(i).and_then(|p| p.caption_of);
    let differ = caption(st, first) != caption(st, last);
    let start = range.start;
    st.delete(range);
    let empty = st.text.get(..start).is_some_and(|t| t.is_empty() || t.ends_with('\n'))
        && st.text.get(start..).is_some_and(|t| t.is_empty() || t.starts_with('\n'));
    if differ
        && empty
        && let Some(p) = st.paras.get_mut(first)
    {
        p.caption_of = None;
    }
}

/// Replace `old` of `st` with `text` and a copy of `clip` at each of `clip_at` (offsets in
/// `text`). `formats` covers `text`. Returns the length of what went in.
fn replace_piece(
    st: &mut Story,
    old: Range<usize>,
    text: &str,
    formats: &[(Range<usize>, CharFormat)],
    clip_at: &[usize],
    clip: Option<&mut ClipIn<'_>>,
) -> usize {
    let clip = clip.filter(|_| !clip_at.is_empty());
    // Next to a table, a copy may bring the return that keeps the table alone: it goes in before
    // the old one goes. Elsewhere the old text goes first; it may be a table itself.
    let beside_table =
        st.text.get(..old.start).is_some_and(|t| t.ends_with(TABLE_ANCHOR)) || st.text.get(old.end..).is_some_and(|t| t.starts_with(TABLE_ANCHOR));
    let delete_last = clip.is_some() && beside_table;
    if !delete_last {
        delete(st, old.clone());
    }
    let len = st.len();
    if !text.is_empty() {
        // In one insert, with every return a table needs.
        let first = formats.first().map_or_else(|| st.insert_format_at(old.start).clone(), |(_, f)| f.clone());
        st.insert_with(old.start, text, first);
        for (r, f) in formats.iter().skip(1) {
            st.format_chars(old.start + r.start..old.start + r.end, |have| *have = f.clone());
        }
    }
    if let Some(clip) = clip {
        // Taken after the delete, which may free the id of a table.
        let before = anchored_table_ids(st);
        for &at in clip_at.iter().rev() {
            st.insert_story(old.start + at, clip.copy);
        }
        clip.tables.extend(anchored_table_ids(st).difference(&before).copied());
    }
    let put_in = st.len() - len;
    if delete_last {
        delete(st, old.start + put_in..old.end + put_in);
    }
    put_in
}

/// Make the touching `edits` (sorted) in `st`, whose text up to their end is as found, with a copy
/// of `clip` at each of their `clip_at`. A marker of the match that isn't kept goes with what it
/// carries, as [`Story::delete`] removes it. `formatted`: the Change also formats the new text, so
/// a match whose text stays the same is still changed.
pub(super) fn make(st: &mut Story, edits: &mut [Edit], mut clip: Option<&mut ClipIn<'_>>, formatted: bool) -> Result<Made> {
    let moved = || bad("find.change", "a marker the change keeps is no longer where it was found");
    let (Some(start), Some(end)) = (edits.first().map(|e| e.range.start), edits.last().map(|e| e.range.end)) else { return Ok(Made::default()) };
    let table = |c: Option<char>| c == Some(TABLE_ANCHOR);
    let before = |at: usize| st.text.get(..at).and_then(|t| t.chars().next_back());
    let next = st.text.get(end..).and_then(|t| t.chars().next());
    let run = join(edits, before(start), next, clip.as_deref().map(|c| c.copy.text.as_str()));
    let copy_len = clip.as_deref().map_or(0, |c| c.copy.len());

    // What stays: the kept markers, and returns between them.
    let mut fixed: Vec<Fixed> = Vec::with_capacity(run.kept.len());
    let (mut old, mut new, mut after_table) = (start, 0, table(before(start)));
    for k in run.kept.iter().map(Some).chain([None]) {
        let marker = match k {
            Some(k) => {
                let c = st.text.get(k.from..).and_then(|t| t.chars().next()).ok_or_else(moved)?;
                if !run.text.get(k.at..).is_some_and(|t| t.starts_with(c)) {
                    return Err(moved());
                }
                Fixed { old: k.from, new: k.at, len: c.len_utf8() }
            }
            None => Fixed { old: end, new: run.text.len(), len: 0 },
        };
        let (was, now) = (st.text.get(old..marker.old).ok_or_else(moved)?, run.text.get(new..marker.new).ok_or_else(moved)?);
        // A copy that goes in first is what stands next to the table.
        let next_to_table = after_table && run.clip_at.binary_search(&new).is_err();
        fixed.extend(returns_kept(was, old, now, new, next_to_table));
        fixed.push(marker);
        (old, new) = (marker.old + marker.len, marker.new + marker.len);
        after_table = st.text.get(marker.old..old).is_some_and(|t| t.starts_with(TABLE_ANCHOR));
    }

    let mut out = Made::default();
    let mut formats_of_run: Vec<(Range<usize>, CharFormat)> = Vec::new();
    let mut kept = run.kept.iter().peekable();
    let mut clips = run.clip_at.iter().peekable();
    for (e, part) in edits.iter().zip(&run.parts) {
        let was = st.text.get(e.range.clone()).ok_or_else(moved)?;
        let text = run.text.get(part.text.clone()).ok_or_else(moved)?;
        let markers: Vec<Fixed> = std::iter::from_fn(|| kept.next_if(|k| k.at < part.text.end))
            .map(|k| Fixed {
                old: k.from,
                new: k.at - part.text.start,
                len: st.text.get(k.from..).and_then(|t| t.chars().next()).map_or(0, char::len_utf8),
            })
            .collect();
        for _ in 0..part.clips {
            clips.next();
        }
        let then = match clips.peek() {
            Some(at) if **at == part.text.end => clip.as_deref().and_then(|c| c.copy.text.chars().next()),
            _ => run.text.get(part.text.end..).and_then(|t| t.chars().next()).or(next),
        };
        // Beside a table (now, or once every edit is made) or over one, only what differs takes a
        // new format; elsewhere the new text takes one format throughout.
        let trim = !markers.is_empty() || table(part.prev) || table(then) || table(before(e.range.start)) || was.contains(TABLE_ANCHOR);
        let here = formats(st, &e.range, text, &markers, trim);
        for (r, f) in here {
            let r = part.text.start + r.start..part.text.start + r.end;
            // Equal formats side by side are one, so a run of many short matches stays quick.
            match formats_of_run.last_mut() {
                Some((last, same)) if last.end == r.start && *same == f => last.end = r.end,
                _ => formats_of_run.push((r, f)),
            }
        }
        let stays = part.returns && !formatted && part.clips == 0 && was == text;
        out.lens.push((!stays).then_some(text.len() + part.clips * copy_len));
    }

    // Back to front, so the offsets in the text as found stay right.
    let whole = st.len();
    let (mut old_end, mut new_end) = (end, run.text.len());
    let first = Fixed { old: start, new: 0, len: 0 };
    let mut formats = formats_of_run.as_slice();
    let mut clips = run.clip_at.as_slice();
    // The last one is the end of the run.
    for f in fixed.iter().rev().skip(1).chain([&first]) {
        let (old, new) = (f.old + f.len..old_end, f.new + f.len..new_end);
        let (text, here);
        (clips, here) = clips.split_at(clips.partition_point(|&at| at < new.start));
        let from = formats.partition_point(|(r, _)| r.end <= new.start);
        let own: Vec<_> = formats
            .get(from..)
            .unwrap_or_default()
            .iter()
            .filter(|(r, _)| r.start < new.end)
            .map(|(r, f)| (r.start.max(new.start) - new.start..r.end.min(new.end) - new.start, f.clone()))
            .collect();
        // The piece's first format may reach into the one before it.
        formats = formats.get(..(from + 1).min(formats.len())).unwrap_or_default();
        text = run.text.get(new.clone()).ok_or_else(moved)?;
        let here: Vec<usize> = here.iter().map(|at| at - new.start).collect();
        if !old.is_empty() || !text.is_empty() || !here.is_empty() {
            let put_in = replace_piece(st, old.clone(), text, &own, &here, clip.as_deref_mut());
            out.changes.push((old, put_in));
        }
        (old_end, new_end) = (f.old, f.new);
    }
    out.changes.reverse();
    // From the story, which knows every return that went in.
    let len = (end - start + st.len()).saturating_sub(whole);
    let sum: usize = out.lens.iter().zip(edits.iter()).map(|(l, e)| l.unwrap_or(e.range.len())).sum();
    if let Some(Some(last)) = out.lens.last_mut() {
        *last = (*last + len).saturating_sub(sum);
    }
    Ok(out)
}
