//! Table captions: the host-story paragraphs flagged with `ParaFormat::caption_of` that sit
//! directly before or after a table's anchor paragraph (`TableOptions::caption_position`). The
//! host story is the one whose text anchors the table: the story itself, or the parent cell's text
//! for a nested table.

use std::ops::Range;

use designcraft_doc::{CaptionPosition, CellAddr, CharFormat, ItemId, ParaFormat, Story};

use super::options::CaptionEdit;
use super::target::Tgt;
use super::{Document, Result, Selection, Session, StoryId, bad};

const CMD: &str = "table.options";

/// Host-story paragraph indices, ascending, of table `table`'s caption.
pub(super) fn paragraphs(doc: &Document, story: StoryId, table: u64) -> Vec<usize> {
    doc.story(story).and_then(|st| st.table_host(table)).map(|st| st.caption_paras(table)).unwrap_or_default()
}

/// A change to the host story's text, for the text ranges and the selection that point into it.
enum Change {
    /// The range was replaced by this many bytes.
    Replace(Range<usize>, usize),
    /// The range moved to this offset (counted after its removal).
    Move(Range<usize>, usize),
    /// A return was added at this offset, after a caret there.
    Return(usize),
}

/// The caption part of `table.options`: move the caption to `e.position`, then make it
/// `e.paragraphs` long.
pub(super) fn apply(s: &mut Session, g: &Tgt, e: &CaptionEdit) -> Result<()> {
    // An edit that changes nothing leaves the document as it is: no undo step, no unsaved mark.
    // The table may be nested in a cell: its caption sits in the host story.
    let unchanged = s.doc()?.doc.story(g.story).and_then(|root| {
        let position = root.find_table(g.table)?.options.caption_position;
        let n = root.table_host(g.table)?.caption_paras(g.table).len();
        Some(e.position.is_none_or(|p| p == position) && e.paragraphs.is_none_or(|k| k == n))
    });
    if unchanged == Some(true) {
        return Ok(());
    }
    s.edit(|d, sel| {
        let style = e.style.as_ref().map(|name| ParaFormat { style: name.clone(), ..ParaFormat::default() });
        let parent = d.story(g.story).and_then(|st| st.table_parent(g.table)).ok_or_else(|| bad(CMD, "no table"))?;
        let st = d.text_story_mut(g.story, parent).ok_or_else(|| bad(CMD, "no story"))?;
        let mut changes = Vec::new();
        if let Some(position) = e.position {
            move_to(st, g.table, position, &mut changes)?;
        }
        if let Some(n) = e.paragraphs {
            set_count(st, g.table, n, style, &mut changes)?;
        }
        for c in &changes {
            // Only the story's own text indexes the document's text ranges.
            if parent.is_none() {
                match c {
                    Change::Replace(r, len) => d.adjust_text_ranges(g.story, r.clone(), *len),
                    Change::Move(r, to) => d.move_text_ranges(g.story, r.clone(), *to),
                    Change::Return(at) => d.adjust_text_ranges(g.story, *at..*at, 1),
                }
            }
            shift_selection(sel, g.story, parent, c);
        }
        Ok(())
    })
}

fn anchor_para(st: &Story, table: u64) -> Result<usize> {
    st.paras.iter().position(|p| p.table == Some(table)).ok_or_else(|| bad(CMD, "no table anchor"))
}

fn position_of(st: &Story, table: u64) -> Result<CaptionPosition> {
    st.find_table(table).map(|t| t.options.caption_position).ok_or_else(|| bad(CMD, "no table"))
}

/// Give back the `(object, caption)` links in `links` that a removal cleared, where both items
/// are in `st` again.
fn restore_caption_links(st: &mut Story, links: &[(ItemId, ItemId)]) {
    let present: std::collections::HashSet<ItemId> = st.objects.iter().map(|o| o.item.id).collect();
    for obj in &mut st.objects {
        if obj.caption_id.is_none()
            && let Some(&(_, caption)) = links.iter().find(|(id, _)| *id == obj.item.id)
            && present.contains(&caption)
        {
            std::sync::Arc::make_mut(obj).caption_id = Some(caption);
        }
    }
}

/// Move the caption paragraphs, with their text and formats, to the `position` side of the anchor
/// paragraph, and record the position on the table.
fn move_to(st: &mut Story, table: u64, position: CaptionPosition, changes: &mut Vec<Change>) -> Result<()> {
    let old = position_of(st, table)?;
    if old == position {
        return Ok(());
    }
    let run = st.caption_paras(table);
    let (Some(&first), Some(&last)) = (run.first(), run.last()) else {
        set_position(st, table, position);
        return Ok(());
    };
    let ranges = st.para_ranges();
    let anchor = anchor_para(st, table)?;
    let slice = st.extract(ranges[first].start..ranges[last].end);
    let formats: Vec<ParaFormat> = run.iter().map(|&i| st.paras[i].clone()).collect();
    let mark = st.char_format_at(ranges[last].end).clone();
    // The block that moves, with one return, and where it lands once removed.
    let moved = match old {
        CaptionPosition::Before => ranges[first].start..ranges[anchor].start,
        CaptionPosition::After => ranges[first].start..(ranges[last].end + 1).min(st.len()),
    };
    let to = match old {
        CaptionPosition::Before => moved.start + ranges[anchor].len() + 1,
        CaptionPosition::After => ranges[anchor].start,
    };
    // An `after` caption that ends the story has no return of its own: it gains one, moves with
    // it, and the return before it, now at the story's end, goes. A caret at the end of the anchor
    // paragraph stays there, and one at the end of the caption moves with it.
    // A `before` caption whose anchor paragraph ends the story lands past a return that paragraph
    // lacks: the anchor paragraph gains one at the story's end, the caption moves past it, and the
    // caption's own return, now at the story's end, goes.
    let record = if old == CaptionPosition::After && ranges[last].end >= st.len() {
        let (start, end) = (ranges[first].start, ranges[last].end);
        let len = end - start;
        vec![Change::Return(end), Change::Move(start..end + 1, to), Change::Replace(start + len..start + len + 1, 0)]
    } else if old == CaptionPosition::Before && ranges[anchor].end >= st.len() {
        let end = ranges[anchor].end;
        vec![Change::Return(end), Change::Move(moved, to), Change::Replace(end..end + 1, 0)]
    } else {
        vec![Change::Move(moved, to)]
    };
    // Objects that name an object in the caption as their caption lose that link when the caption
    // is removed; the same items come back with it, so the links are put back.
    let links: Vec<(ItemId, ItemId)> = st.objects.iter().filter_map(|o| Some((o.item.id, o.caption_id?))).collect();
    remove(st, table);
    set_position(st, table, position);
    let anchor = anchor_para(st, table)?;
    let at = match position {
        CaptionPosition::Before => anchor,
        CaptionPosition::After => anchor + 1,
    };
    insert_empty(st, at, 1, mark);
    let start = st.para_ranges()[at].start;
    st.insert_moved(start, &slice);
    restore_caption_links(st, &links);
    for (k, f) in formats.into_iter().enumerate() {
        if let Some(p) = st.paras.get_mut(at + k) {
            *p = ParaFormat { table: None, caption_of: Some(table), ..f };
        }
    }
    changes.extend(record);
    Ok(())
}

fn set_position(st: &mut Story, table: u64, position: CaptionPosition) {
    if let Some(t) = st.table_mut(table) {
        t.options.caption_position = position;
    }
}

/// Make the caption `n` paragraphs long. New paragraphs go on the outer side, formatted `style` or
/// else like the anchor paragraph. Dropped paragraphs are the outermost: they lose the flag and keep
/// their text, and the empty ones among them are deleted.
fn set_count(st: &mut Story, table: u64, n: usize, style: Option<ParaFormat>, changes: &mut Vec<Change>) -> Result<()> {
    let position = position_of(st, table)?;
    let run = st.caption_paras(table);
    let anchor = anchor_para(st, table)?;
    if n > run.len() {
        let add = n - run.len();
        let (fmt, mark) = match style {
            Some(f) => (f, CharFormat::default()),
            None => {
                let a = st.table_anchor(table).unwrap_or_default();
                (st.paras[anchor].clone(), st.format_after(a).clone())
            }
        };
        let at = match position {
            CaptionPosition::Before => run.first().copied().unwrap_or(anchor),
            CaptionPosition::After => run.last().copied().unwrap_or(anchor) + 1,
        };
        let pos = insert_empty(st, at, add, mark);
        for p in st.paras.iter_mut().skip(at).take(add) {
            *p = ParaFormat { table: None, caption_of: Some(table), ..fmt.clone() };
        }
        changes.push(Change::Replace(pos..pos, add));
    } else if n < run.len() {
        let drop = run.len() - n;
        let outer: Vec<usize> = match position {
            CaptionPosition::Before => run[..drop].to_vec(),
            CaptionPosition::After => run[n..].to_vec(),
        };
        for &i in &outer {
            st.paras[i].caption_of = None;
        }
        for &i in outer.iter().rev() {
            if st.para_ranges().get(i).is_some_and(Range::is_empty) {
                let r = delete_empty(st, i);
                changes.push(Change::Replace(r, 0));
            }
        }
    }
    Ok(())
}

/// Insert `n` empty paragraphs so they become paragraphs `at..at + n` (their returns formatted
/// `mark`). The new paragraphs copy a neighbour's format, which callers overwrite. Returns the byte
/// offset of the insertion.
fn insert_empty(st: &mut Story, at: usize, n: usize, mark: CharFormat) -> usize {
    let pos = st.para_ranges().get(at).map_or(st.len(), |r| r.start);
    st.insert_with(pos, &"\n".repeat(n), mark);
    pos
}

/// Delete empty paragraph `i` with one return, keeping its neighbour's format. Returns the deleted
/// byte range.
fn delete_empty(st: &mut Story, i: usize) -> Range<usize> {
    let start = st.para_ranges()[i].start;
    if start > 0 {
        // The return before it: the paragraph before absorbs it and keeps its own format. Deleting
        // it would hand an empty paragraph before the dropped paragraph's caption flag.
        let keep = st.paras.get(i - 1).cloned();
        st.delete(start - 1..start);
        if let (Some(f), Some(p)) = (keep, st.paras.get_mut(i - 1)) {
            *p = f;
        }
        return start - 1..start;
    }
    // The first paragraph: its own return, after which the next paragraph keeps its format.
    let next = st.paras.get(1).cloned();
    st.delete(0..1);
    if let (Some(f), Some(p)) = (next, st.paras.first_mut()) {
        *p = f;
    }
    0..1
}

/// Delete table `table`'s caption paragraphs with the return that separates them from the anchor
/// paragraph, which keeps its own format. Returns the deleted byte range, or `None` without a
/// caption.
pub(super) fn remove(st: &mut Story, table: u64) -> Option<Range<usize>> {
    let run = st.caption_paras(table);
    let (&first, &last) = (run.first()?, run.last()?);
    let ranges = st.para_ranges();
    let anchor = anchor_para(st, table).ok()?;
    let anchor_fmt = st.paras[anchor].clone();
    let r = if first < anchor { ranges[first].start..ranges[anchor].start } else { ranges[anchor].end..ranges[last].end };
    st.delete(r.clone());
    // Deleting a `before` caption merges it into the anchor paragraph, which took the first
    // caption paragraph's format.
    if let Ok(anchor) = anchor_para(st, table) {
        st.paras[anchor] = ParaFormat { caption_of: None, ..anchor_fmt };
    }
    Some(r)
}

/// Keep a caret or text selection in the host story (`story`'s own text, or cell `host`'s) on the
/// same text after `c`.
fn shift_selection(sel: &mut Selection, story: StoryId, host: Option<CellAddr>, c: &Change) {
    let Some(t) = sel.text.as_mut().filter(|t| t.story == story && t.cell == host) else { return };
    let shift = |p: usize| match c {
        Change::Replace(r, len) if p >= r.end => p - r.len() + len,
        Change::Replace(r, _) => p.min(r.start),
        Change::Move(r, to) if r.contains(&p) => to + (p - r.start),
        Change::Move(r, to) => {
            let p = if p >= r.end { p - r.len() } else { p };
            if p >= *to { p + r.len() } else { p }
        }
        Change::Return(at) if p > *at => p + 1,
        Change::Return(_) => p,
    };
    t.anchor = shift(t.anchor);
    t.focus = shift(t.focus);
}
