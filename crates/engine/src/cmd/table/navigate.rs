//! Keyboard moves in a table: arrows across cells, jumps to a row's, column's or frame's ends,
//! Shift+arrows growing a cell range, and Select Cell.

use std::ops::RangeInclusive;

use designcraft_doc::{ItemId, TextDirection};

use super::selection::entering;
use super::{CellAddr, CellRange, Result, Selection, Session, StoryId, Table, TableSel, TextSel, Value, bad, json};

/// An arrow key's direction as drawn on screen. In a right-to-left table, `Right` is logically
/// backward (toward column 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

impl Arrow {
    /// `left`, `right`, `up` or `down`.
    pub(crate) fn parse(dir: &str) -> Option<Self> {
        match dir {
            "left" => Some(Arrow::Left),
            "right" => Some(Arrow::Right),
            "up" => Some(Arrow::Up),
            "down" => Some(Arrow::Down),
            _ => None,
        }
    }

    /// The grid step in a table drawn in `direction`: column 0 is at the right in a right-to-left
    /// table, so the horizontal arrows swap there.
    fn step(self, direction: TextDirection) -> Step {
        let rtl = direction == TextDirection::RightToLeft;
        match self {
            Arrow::Up => Step::Up,
            Arrow::Down => Step::Down,
            Arrow::Right if rtl => Step::Back,
            Arrow::Right => Step::Forward,
            Arrow::Left if rtl => Step::Forward,
            Arrow::Left => Step::Back,
        }
    }
}

/// A step on the grid; `Forward` and `Back` go by column index.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Forward,
    Back,
    Up,
    Down,
}

/// The owner cells of a table's grid positions.
struct Grid {
    owners: Vec<(usize, usize)>,
    nr: usize,
    nc: usize,
}

impl Grid {
    fn of(t: &Table) -> Self {
        Grid { owners: t.owners(), nr: t.nrows(), nc: t.ncols() }
    }

    fn owner(&self, r: usize, c: usize) -> (usize, usize) {
        self.owners.get(r * self.nc + c).copied().unwrap_or((r, c))
    }

    /// The grid range the owner cell at `at` covers.
    fn cell(&self, at: (usize, usize)) -> CellRange {
        let (r, c) = at;
        let mut r1 = r;
        while r1 + 1 < self.nr && self.owner(r1 + 1, c) == at {
            r1 += 1;
        }
        let mut c1 = c;
        while c1 + 1 < self.nc && self.owner(r, c1 + 1) == at {
            c1 += 1;
        }
        CellRange { r0: r, c0: c, r1, c1 }
    }

    fn last(&self) -> (usize, usize) {
        (self.nr.saturating_sub(1), self.nc.saturating_sub(1))
    }
}

/// The text selection and its table cell; footnote text, also addressed as a cell, is refused.
fn current(s: &Session, id: &str) -> Result<(TextSel, CellAddr)> {
    let t = s.doc()?.selection.text.ok_or_else(|| bad(id, "no caret"))?;
    let c = t.cell.filter(|c| c.footnote_id().is_none()).ok_or_else(|| bad(id, "not in a table cell"))?;
    Ok((t, c))
}

fn table_of<'a>(s: &'a Session, story: StoryId, table: u64, id: &str) -> Result<&'a Table> {
    s.doc()?.doc.story(story).and_then(|x| x.find_table(table)).ok_or_else(|| bad(id, "no table"))
}

/// Where a cell covering rows `rows` is shown: in frame `prefer` when a fragment of the table there
/// shows one of the rows (repeated header and footer rows count), else in the first fragment that
/// holds one of them as a row of its own. Returns that frame and the fragment's own rows (repeated
/// rows left out); `None` when the rows are overset.
fn shown(s: &Session, story: StoryId, table: u64, rows: &RangeInclusive<usize>, prefer: Option<ItemId>) -> Option<(ItemId, Vec<usize>)> {
    let st = s.doc().ok()?;
    let cs = s.cache.get(&st.doc, story, None);
    let has = |list: &[(usize, f64, f64)]| list.iter().any(|(r, ..)| rows.contains(r));
    // A nested table's rows count only where its container cells show them, as for Go to Row.
    let frags = || {
        cs.frames.iter().flat_map(|ft| {
            super::compose::placed_table_frags(ft, table).into_iter().map(move |(f, place, clip)| {
                let shown = |list: &[(usize, f64, f64)]| -> Vec<(usize, f64, f64)> {
                    let band = |&&(_, top, bottom): &&(usize, f64, f64)| {
                        super::selection::shown_in_clip(place, clip, designcraft_geom::Rect::new(f.rect.x0, top, f.rect.x1, bottom))
                    };
                    list.iter().filter(band).copied().collect()
                };
                (ft.frame, shown(&f.rows), shown(&f.repeated_rows))
            })
        })
    };
    let (frame, rows, _) =
        frags().find(|(fid, own, repeated)| Some(*fid) == prefer && (has(own) || has(repeated))).or_else(|| frags().find(|(_, own, _)| has(own)))?;
    Some((frame, rows.iter().map(|r| r.0).collect()))
}

/// `table.selectCell` (spec section 5).
pub(super) fn select_cell(s: &mut Session) -> Result<Value> {
    const ID: &str = "table.selectCell";
    let (t, c) = current(s, ID)?;
    let tb = table_of(s, t.story, c.table, ID)?;
    let g = Grid::of(tb);
    let (row, col) = g.owner(c.row, c.col);
    let range = tb.expand_range(g.cell((row, col)));
    let st = s.doc_mut()?;
    st.selection = Selection {
        cells: Some(TableSel { story: t.story, table: c.table, range }),
        text: Some(TextSel { anchor: 0, focus: 0, cell: Some(CellAddr { table: c.table, row, col }), ..t }),
        ..Default::default()
    };
    st.bump_revision();
    Ok(json!({"story": t.story.0, "table": c.table, "range": range}))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Jump {
    FirstInRow,
    LastInRow,
    FirstInColumn,
    LastInColumn,
    FirstRowInFrame,
    LastRowInFrame,
}

const JUMPS: &str = "firstInRow, lastInRow, firstInColumn, lastInColumn, firstRowInFrame or lastRowInFrame";

/// `table.moveToCell {to}` (spec section 3).
pub(super) fn move_to_cell(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.moveToCell";
    let to = p.get("to").ok_or_else(|| bad(ID, format!("`to` required ({JUMPS})")))?;
    let jump = match to.as_str() {
        Some("firstInRow") => Jump::FirstInRow,
        Some("lastInRow") => Jump::LastInRow,
        Some("firstInColumn") => Jump::FirstInColumn,
        Some("lastInColumn") => Jump::LastInColumn,
        Some("firstRowInFrame") => Jump::FirstRowInFrame,
        Some("lastRowInFrame") => Jump::LastRowInFrame,
        _ => return Err(bad(ID, format!("unknown `to` {to} ({JUMPS})"))),
    };
    let (t, c) = current(s, ID)?;
    let g = Grid::of(table_of(s, t.story, c.table, ID)?);
    let here = g.cell(g.owner(c.row, c.col));
    let (last_row, last_col) = g.last();
    let (row, col, frame) = match jump {
        Jump::FirstRowInFrame | Jump::LastRowInFrame => {
            let not_shown = || bad(ID, "the cell is not in a frame");
            let (frame, rows) = shown(s, t.story, c.table, &(here.r0..=here.r1), t.frame).ok_or_else(not_shown)?;
            let at = if jump == Jump::FirstRowInFrame { rows.iter().min() } else { rows.iter().max() };
            let (row, col) = g.owner(*at.ok_or_else(not_shown)?, here.c0);
            (row, col, Some(frame))
        }
        _ => {
            let (row, col) = match jump {
                Jump::FirstInRow => g.owner(here.r0, 0),
                Jump::LastInRow => g.owner(here.r0, last_col),
                Jump::FirstInColumn => g.owner(0, here.c0),
                _ => g.owner(last_row, here.c0),
            };
            let target = g.cell((row, col));
            (row, col, shown(s, t.story, c.table, &(target.r0..=target.r1), t.frame).map(|(f, _)| f))
        }
    };
    let st = s.doc_mut()?;
    st.selection = entering(&st.doc, TextSel { anchor: 0, focus: 0, frame, cell: Some(CellAddr { table: c.table, row, col }), ..t });
    st.bump_revision();
    Ok(json!({"row": row, "col": col, "frame": frame.map(|f| f.0)}))
}

/// `table.extendSelection {dir}`: parses `dir`, then [`extend_cells`].
pub(super) fn extend_selection(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.extendSelection";
    let dir = p.get("dir").ok_or_else(|| bad(ID, "`dir` required (left, right, up or down)"))?;
    let arrow = dir.as_str().and_then(Arrow::parse).ok_or_else(|| bad(ID, format!("unknown `dir` {dir} (left, right, up or down)")))?;
    extend_cells(s, arrow)
}

/// Spec section 2 rule 2: grow or shrink the selected cell range by one grid step from its anchor
/// cell; with no cell range, first select the current cell. Sets the selection and bumps the
/// revision. Returns `{"range": CellRange}`. `text.move` with `extend` calls this.
pub(crate) fn extend_cells(s: &mut Session, arrow: Arrow) -> Result<Value> {
    const ID: &str = "table.extendSelection";
    let (t, c) = current(s, ID)?;
    let tb = table_of(s, t.story, c.table, ID)?;
    let g = Grid::of(tb);
    let (row, col) = g.owner(c.row, c.col);
    let anchor = g.cell((row, col));
    let (last_row, last_col) = g.last();
    // A stored range can cover part of a merged cell (`table.select` of one position): it counts whole.
    let from = s.doc()?.selection.cells.filter(|cs| cs.story == t.story && cs.table == c.table).map_or(anchor, |cs| {
        tb.expand_range(CellRange {
            r0: cs.range.r0.min(last_row),
            c0: cs.range.c0.min(last_col),
            r1: cs.range.r1.min(last_row),
            c1: cs.range.c1.min(last_col),
        })
    });
    // The focus the last extension left, while nothing has changed since; otherwise the range's
    // corner opposite the anchor cell. A merged cell widens the range on the other axis, so the
    // corner alone would move the focus there.
    let st = s.doc()?;
    let held = s.cell_focus.filter(|(sel, rev, _)| *rev == st.revision && st.selection.cells == Some(*sel)).map(|(_, _, f)| f);
    let (mut fr, mut fc) =
        held.unwrap_or((if anchor.r0 <= from.r0 { from.r1 } else { from.r0 }, if anchor.c0 <= from.c0 { from.c1 } else { from.c0 }));
    let step = arrow.step(tb.options.direction);
    // Step until the range changes: a step inside a merged cell can leave the range as it was.
    let range = loop {
        let moved = match step {
            Step::Forward if fc < last_col => {
                fc += 1;
                true
            }
            Step::Back if fc > 0 => {
                fc -= 1;
                true
            }
            Step::Down if fr < last_row => {
                fr += 1;
                true
            }
            Step::Up if fr > 0 => {
                fr -= 1;
                true
            }
            _ => false,
        };
        let range = tb.expand_range(CellRange { r0: anchor.r0.min(fr), c0: anchor.c0.min(fc), r1: anchor.r1.max(fr), c1: anchor.c1.max(fc) });
        if range != from || !moved {
            break range;
        }
    };
    let cells = TableSel { story: t.story, table: c.table, range };
    let st = s.doc_mut()?;
    st.selection = Selection {
        cells: Some(cells),
        text: Some(TextSel { anchor: 0, focus: 0, cell: Some(CellAddr { table: c.table, row, col }), ..t }),
        ..Default::default()
    };
    st.bump_revision();
    let rev = st.revision;
    s.cell_focus = Some((cells, rev, (fr, fc)));
    Ok(json!({"range": range}))
}

/// Spec section 1 rule 3 (and section 8's graphic-cell entry): the caret in the current cell could
/// not move further toward `arrow`; move it to the neighbouring cell (wrapping in its row or
/// column) or, logically backward from the cell that owns (0, 0), before the table. Sets the
/// selection (cells cleared, except a graphic cell entered as a cell selection) and bumps the
/// revision. Returns `{"pos", "cell": {"row", "col"}}` or `{"pos", "left": "before"}`.
pub(crate) fn leave_cell(s: &mut Session, arrow: Arrow) -> Result<Value> {
    const ID: &str = "text.move";
    let (t, c) = current(s, ID)?;
    let tb = table_of(s, t.story, c.table, ID)?;
    let g = Grid::of(tb);
    let (last_row, last_col) = g.last();
    let here = g.cell(g.owner(c.row, c.col));
    let step = arrow.step(tb.options.direction);
    // A neighbour is entered through its top row and left column; past an end the move wraps
    // within the row or column.
    let next = match step {
        Step::Back if (here.r0, here.c0) == (0, 0) => None,
        Step::Back => Some(g.owner(here.r0, if here.c0 > 0 { here.c0 - 1 } else { last_col })),
        Step::Forward => Some(g.owner(here.r0, if here.c1 < last_col { here.c1 + 1 } else { 0 })),
        Step::Down => Some(g.owner(if here.r1 < last_row { here.r1 + 1 } else { 0 }, here.c0)),
        Step::Up => Some(g.owner(if here.r0 > 0 { here.r0 - 1 } else { last_row }, here.c0)),
    };
    let Some((row, col)) = next else {
        return before_table(s, t, c.table);
    };
    let target = g.cell((row, col));
    let graphic = tb.cell(row, col).is_some_and(|x| x.graphic.is_some());
    let frame = shown(s, t.story, c.table, &(target.r0..=target.r1), t.frame).map(|(f, _)| f);
    let cell = CellAddr { table: c.table, row, col };
    let st = s.doc_mut()?;
    // Entering forward or down starts at the text's start, backward or up at its end.
    let pos = if graphic || matches!(step, Step::Forward | Step::Down) { 0 } else { st.doc.text_story(t.story, Some(cell)).map_or(0, |x| x.len()) };
    st.selection = entering(&st.doc, TextSel { anchor: pos, focus: pos, frame, cell: Some(cell), ..t });
    st.bump_revision();
    Ok(json!({"pos": pos, "cell": {"row": row, "col": col}}))
}

/// The caret before the table, in the story that holds it (the parent cell's for a nested table):
/// typing there starts a paragraph before the table.
fn before_table(s: &mut Session, t: TextSel, table: u64) -> Result<Value> {
    let st = s.doc_mut()?;
    let story = st.doc.story(t.story);
    let cell = story.and_then(|x| x.table_parent(table)).ok_or_else(|| bad("text.move", "no table"))?;
    let pos = story.and_then(|x| x.table_host(table)).and_then(|x| x.table_anchor(table)).ok_or_else(|| bad("text.move", "no table"))?;
    st.selection = Selection::text(TextSel { anchor: pos, focus: pos, cell, ..t });
    st.bump_revision();
    Ok(json!({"pos": pos, "left": "before"}))
}
