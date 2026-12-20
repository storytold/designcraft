//! Reading markers: point markers in a range and in reading order through table cells, and
//! condition and tracked-change spans.

use std::ops::Range;

use super::{POINT_MARKS, PointAt, PointKind, PointPath};
use crate::ChangeMark;
use crate::anchored::NESTING;
use crate::notes::FOOTNOTE_TABLE;
use crate::selection::CellAddr;
use crate::story::{Story, TABLE_ANCHOR};

/// A span of text found by [`Story::attr_spans`]: the conditions and tracked change on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrSpan<'a> {
    pub range: Range<usize>,
    pub conditions: &'a [String],
    pub change: ChangeMark,
}

/// The first char boundary at or after `i`, at most `s.len()`.
fn ceil_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// `r` clamped to `s`, holding exactly the characters that start inside `r`.
fn clamp(s: &str, r: Range<usize>) -> Range<usize> {
    let a = ceil_boundary(s, r.start);
    a..ceil_boundary(s, r.end).max(a)
}

impl Story {
    /// Every point marker whose character starts inside `range` (clamped), in text order.
    pub fn points(&self, range: Range<usize>) -> impl Iterator<Item = PointAt> {
        let r = clamp(&self.text, range);
        let mut seen = [0usize; POINT_MARKS.len()];
        for c in self.text[..r.start].chars() {
            if let Some(k) = POINT_MARKS.iter().position(|&m| m == c) {
                seen[k] += 1;
            }
        }
        let start = r.start;
        self.text[r].char_indices().filter_map(move |(i, ch)| {
            let k = POINT_MARKS.iter().position(|&m| m == ch)?;
            let index = seen[k];
            seen[k] += 1;
            Some(PointAt { ch, pos: start + i, index })
        })
    }

    /// The maximal spans inside `range` (clamped) over which the runs' conditions and tracked
    /// change are both equal, in text order. Text with neither gives no span.
    pub fn attr_spans(&self, range: Range<usize>) -> impl Iterator<Item = AttrSpan<'_>> {
        let r = clamp(&self.text, range);
        let mut out: Vec<AttrSpan<'_>> = Vec::new();
        for (run, f) in self.runs() {
            if run.start >= r.end {
                break;
            }
            let (start, end) = (run.start.max(r.start), run.end.min(r.end));
            if start >= end {
                continue;
            }
            let conditions = f.over.conditions.as_deref().unwrap_or(&[]);
            let change = f.over.change.unwrap_or_default();
            match out.last_mut() {
                Some(last) if last.range.end == start && last.conditions == conditions && last.change == change => last.range.end = end,
                _ => out.push(AttrSpan { range: start..end, conditions, change }),
            }
        }
        out.into_iter().filter(|s| !s.conditions.is_empty() || s.change != ChangeMark::None)
    }

    /// Every marker of kind `K` in reading order: the story's text, and at each table anchor the
    /// table's cells in row-major order (each merged cell once), walked the same way. Footnote
    /// and endnote texts are not walked; tables nested more than 64 deep are skipped.
    pub fn points_in_reading_order<K: PointKind>(&self) -> Vec<PointPath> {
        let mut out = Vec::new();
        walk::<K>(self, &mut Vec::new(), &mut out);
        out
    }

    /// The story a [`PointPath::cells`] path leads to: each address names a cell (or a position a
    /// merged cell covers) of a table in the story reached so far, or, as in
    /// [`crate::Document::text_story`], a footnote's text.
    pub fn cell_story(&self, path: &[CellAddr]) -> Option<&Story> {
        path.iter().try_fold(self, |st, c| {
            if c.table == FOOTNOTE_TABLE {
                st.note(c.row as u64).map(|n| &n.text)
            } else {
                // A covered position of a merged cell names its owner; `owner` reads a flat grid,
                // so a column past the last one would land in the next row.
                let t = st.tables.get(&c.table)?;
                if c.row >= t.nrows() || c.col >= t.ncols() {
                    return None;
                }
                let (row, col) = t.owner(c.row, c.col);
                t.cell(row, col).map(|x| &x.text)
            }
        })
    }

    /// Mutable [`Story::cell_story`]; bumps the revision of every story on the path, the returned
    /// one included (the composition cache key), and of none when the path doesn't resolve.
    pub fn cell_story_mut(&mut self, path: &[CellAddr]) -> Option<&mut Story> {
        self.cell_story(path)?;
        let mut st = self;
        for c in path {
            let cur = st;
            st = if c.table == FOOTNOTE_TABLE {
                &mut cur.note_mut(c.row as u64)?.text
            } else {
                let t = cur.table_mut(c.table)?;
                let (row, col) = t.owner(c.row, c.col);
                &mut t.cell_mut(row, col)?.text
            };
        }
        st.rev = st.rev.wrapping_add(1);
        Some(st)
    }
}

fn walk<K: PointKind>(st: &Story, cells: &mut Vec<CellAddr>, out: &mut Vec<PointPath>) {
    let mut index = 0;
    let mut para = 0;
    for (pos, ch) in st.text.char_indices() {
        if ch == K::CHAR {
            out.push(PointPath { cells: cells.clone(), pos, index });
            index += 1;
        } else if ch == '\n' {
            para += 1;
        } else if ch == TABLE_ANCHOR && cells.len() < NESTING {
            let Some((&id, table)) = st.paras.get(para).and_then(|p| p.table).and_then(|id| st.tables.get_key_value(&id)) else {
                continue;
            };
            let nc = table.ncols();
            for (i, &(row, col)) in table.owners().iter().enumerate() {
                // A merged cell owns several grid positions; it is walked at its own.
                if (row, col) != (i / nc, i % nc) {
                    continue;
                }
                let Some(cell) = table.cell(row, col) else { continue };
                cells.push(CellAddr { table: id, row, col });
                walk::<K>(&cell.text, cells, out);
                cells.pop();
            }
        }
    }
}
