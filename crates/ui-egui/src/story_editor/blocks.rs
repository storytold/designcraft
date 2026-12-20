//! The Story Editor's blocks: a story's text cut into stretches of text and the tables between them, and the edits of a
//! text block as edits of the story. No block holds a table's anchor character as editable text, so no edit in the
//! editor deletes a table.

use std::collections::HashSet;
use std::ops::Range;

use designcraft_doc::{CellAddr, MAX_TABLE_NESTING, Story, TABLE_ANCHOR, Table};

/// A part of a story's text, as the editor lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    /// Text between tables, before the first or after the last; it may be empty.
    Text(Range<usize>),
    /// A table's anchor character with the paragraph returns that belong to it.
    Table {
        range: Range<usize>,
        table: u64,
        /// The anchor's paragraph.
        para: usize,
    },
}

impl Block {
    /// The bytes of the story the block covers.
    #[cfg(test)]
    pub(crate) fn range(&self) -> Range<usize> {
        match self {
            Block::Text(range) | Block::Table { range, .. } => range.clone(),
        }
    }
}

/// `story`'s text as blocks, in text order. A table block covers its anchor, the return right before it unless the
/// table block before already covers it, and the return right after it. Text blocks are the gaps, each one a block
/// even when empty, so there is a place to type before, between and after tables. The blocks cover the text once.
pub(crate) fn blocks(story: &Story) -> Vec<Block> {
    let text = story.text.as_str();
    let mut out = Vec::new();
    let mut at = 0;
    for (para, range) in story.para_ranges().into_iter().enumerate() {
        let Some(table) = story.paras.get(para).and_then(|p| p.table) else { continue };
        let Some(k) = text[range.clone()].find(TABLE_ANCHOR) else { continue };
        let anchor = range.start + k;
        let mut start = anchor;
        if start > at && text[..start].ends_with('\n') {
            start -= 1;
        }
        let mut end = anchor + TABLE_ANCHOR.len_utf8();
        if text[end..].starts_with('\n') {
            end += 1;
        }
        out.push(Block::Text(at..start));
        out.push(Block::Table { range: start..end, table, para });
        at = end;
    }
    out.push(Block::Text(at..text.len()));
    out
}

/// A table's anchor character starts at byte `at` of `story`.
fn anchor_at(story: &Story, at: usize) -> bool {
    story.text.get(at..).is_some_and(|rest| rest.starts_with(TABLE_ANCHOR)) && story.paras.get(story.para_at(at)).is_some_and(|p| p.table.is_some())
}

/// The returns an insert into the empty text block at `at` takes, so that the text it inserts is a paragraph of its
/// own beside a table: `(before, after)`. A block that touches a table's anchor with no return between them is one
/// whose return the table block holds, or one at the start or end of the story.
fn padding(story: &Story, at: usize) -> (bool, bool) {
    let before = story.text[..at].ends_with(TABLE_ANCHOR) && anchor_at(story, at - TABLE_ANCHOR.len_utf8());
    (before, anchor_at(story, at))
}

/// The edit `(start, end, text)` of the text block over `range`, in bytes of the block's text, as an edit of `story`'s
/// text: shifted by the block's start and, when the block is empty, with the returns that keep tables in paragraphs of
/// their own (typing between two adjacent tables gives `A\nx\nB`, not `A\nxB`).
pub(crate) fn story_edit(story: &Story, range: &Range<usize>, edit: (usize, usize, String)) -> (usize, usize, String) {
    let (a, b, mut text) = edit;
    if range.is_empty() && !text.is_empty() {
        let (before, after) = padding(story, range.start);
        if after {
            text.push('\n');
        }
        if before {
            text.insert(0, '\n');
        }
    }
    (a + range.start, b + range.start, text)
}

/// The paragraphs the style column names beside the text over `range`: the one `range` starts in, then each that
/// starts after it up to `range.end` (a text that ends in a return shows the empty row after it). The text field lays
/// out one paragraph start per entry.
pub(crate) fn label_paras(story: &Story, range: &Range<usize>) -> Range<usize> {
    let first = story.para_at(range.start);
    let breaks = story.text.get(range.clone()).map_or(0, |t| t.matches('\n').count());
    first..first + breaks + 1
}

/// The owning cells of `table` in the order the editor lists them: row by row, a merged cell at its top-left
/// position, covered positions left out.
pub(crate) fn shown_cells(table: &Table) -> Vec<(usize, usize)> {
    let cols = table.ncols().max(1);
    table.owners().into_iter().enumerate().filter(|&(i, owner)| owner == (i / cols, i % cols)).map(|(_, owner)| owner).collect()
}

/// The cells from `story` down to the cell whose text anchors table `id`, outermost first: empty for a table of
/// `story`'s own text. `None` when no table the editor lists has that id: it lists tables down to one level below
/// the deepest it shows the cells of.
pub(crate) fn table_path(story: &Story, id: u64) -> Option<Vec<CellAddr>> {
    fn walk(story: &Story, id: u64, depth: usize, path: &mut Vec<CellAddr>) -> bool {
        let anchored: Vec<&Table> = story.paras.iter().filter_map(|p| p.table).filter_map(|t| story.tables.get(&t)).map(|t| &**t).collect();
        if anchored.iter().any(|t| t.id == id) {
            return true;
        }
        if depth > MAX_TABLE_NESTING {
            return false;
        }
        for table in anchored {
            for (row, col) in shown_cells(table) {
                let Some(cell) = table.cell(row, col) else { continue };
                path.push(CellAddr { table: table.id, row, col });
                if walk(&cell.text, id, depth + 1, path) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let mut path = Vec::new();
    walk(story, id, 1, &mut path).then_some(path)
}

/// Adds to `out` the ids of the tables the editor lists in `story`: the tables of its text, and those nested in their
/// cells down to the depth [`table_path`] looks.
pub(crate) fn table_ids(story: &Story, out: &mut HashSet<u64>) {
    fn walk(story: &Story, depth: usize, out: &mut HashSet<u64>) {
        for table in story.paras.iter().filter_map(|p| p.table).filter_map(|t| story.tables.get(&t)) {
            out.insert(table.id);
            if depth > MAX_TABLE_NESTING {
                continue;
            }
            for cell in table.cells.iter().filter(|cell| !cell.text.tables.is_empty()) {
                walk(&cell.text, depth + 1, out);
            }
        }
    }
    walk(story, 1, out);
}

/// The byte ranges of `story`'s text blocks, in text order.
pub(crate) fn text_ranges(story: &Story) -> impl Iterator<Item = Range<usize>> {
    blocks(story).into_iter().filter_map(|block| match block {
        Block::Text(range) => Some(range),
        Block::Table { .. } => None,
    })
}

/// How a cell is named: its rows and columns, 1-based, counting every row of the grid, and whether it is in a header
/// or footer row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellName {
    pub(crate) rows: (usize, usize),
    pub(crate) cols: (usize, usize),
    pub(crate) header: bool,
    pub(crate) footer: bool,
}

/// The name of the owning cell at `(row, col)` of `table`.
pub(crate) fn cell_name(table: &Table, row: usize, col: usize) -> CellName {
    let (row_span, col_span) = table.cell(row, col).map_or((1, 1), |c| (c.row_span.max(1) as usize, c.col_span.max(1) as usize));
    let last_row = (row + row_span).min(table.nrows().max(row + 1)) - 1;
    let last_col = (col + col_span).min(table.ncols().max(col + 1)) - 1;
    CellName {
        rows: (row + 1, last_row + 1),
        cols: (col + 1, last_col + 1),
        header: row < table.header_rows(),
        footer: row >= table.nrows() - table.footer_rows(),
    }
}

#[cfg(test)]
mod tests {
    use designcraft_doc::{ParaFormat, Story, StoryId, TABLE_ANCHOR, Table};

    use super::{Block, blocks, story_edit};

    fn story(text: &str) -> Story {
        Story::with_text(StoryId(1), text, ParaFormat::default())
    }

    fn table(id: u64) -> Table {
        Table::new(id, 1, 1, 0, 0, 100.0)
    }

    /// The stories the tests split: a table at the start, in the middle and at the end, two adjacent tables, and a
    /// table sharing its paragraph with text.
    fn stories() -> Vec<Story> {
        let mut start = story("Body");
        start.insert_table(0, table(1));
        let mut middle = story("Before\nAfter");
        middle.insert_table(7, table(1));
        let mut end = story("Text");
        end.insert_table(4, table(1));
        let mut adjacent = story("x");
        adjacent.insert_table(0, table(1));
        let at = adjacent.text.find('x').unwrap();
        adjacent.insert_table(at, table(2));
        let mut shared = story("abc\ndef");
        shared.insert_table(4, table(1));
        shared.delete(3..4);
        vec![start, middle, end, adjacent, shared]
    }

    #[test]
    fn blocks_cover_the_story_once_with_one_anchor_per_table_block() {
        for st in stories() {
            st.check().unwrap();
            let bs = blocks(&st);
            let mut at = 0;
            for b in &bs {
                let r = b.range();
                assert_eq!(r.start, at, "blocks follow each other in {:?}: {bs:?}", st.text);
                at = r.end;
                let anchors = st.text[r].matches(TABLE_ANCHOR).count();
                match b {
                    Block::Text(_) => assert_eq!(anchors, 0, "a text block holds no anchor in {:?}: {bs:?}", st.text),
                    Block::Table { .. } => assert_eq!(anchors, 1, "a table block holds its anchor in {:?}: {bs:?}", st.text),
                }
            }
            assert_eq!(at, st.text.len(), "the blocks reach the end of {:?}: {bs:?}", st.text);
            assert_eq!(bs.iter().filter(|b| matches!(b, Block::Table { .. })).count(), st.tables.len());
        }
    }

    /// Typing into the empty block between two adjacent tables, and after a last table with no return after it, keeps
    /// both tables and puts the text in a paragraph of its own.
    #[test]
    fn typing_into_an_empty_block_beside_tables_makes_a_plain_paragraph() {
        let mut adjacent = story("x");
        adjacent.insert_table(0, table(1));
        let at = adjacent.text.find('x').unwrap();
        adjacent.insert_table(at, table(2));
        let mut last = story("Text");
        last.insert_table(4, table(1));
        last.insert_table(0, table(2));
        let n = last.len();
        assert!(last.text.ends_with('\n'), "the fixture's last table has a return after it: {:?}", last.text);
        last.delete(n - 1..n);
        for (mut st, which) in [(adjacent, 1), (last, usize::MAX)] {
            st.check().unwrap();
            let empty: Vec<_> = blocks(&st).into_iter().filter_map(|b| matches!(&b, Block::Text(r) if r.is_empty()).then(|| b.range())).collect();
            let range = if which == usize::MAX { empty.last() } else { empty.get(which) }.cloned();
            let range = range.unwrap_or_else(|| panic!("an empty block in {:?}: {empty:?}", st.text));
            let (a, b, text) = story_edit(&st, &range, (0, 0, "typed".to_owned()));
            st.replace(a..b, &text);
            st.check().unwrap();
            assert_eq!(st.tables.len(), 2, "both tables remain: {:?}", st.text);
            assert_eq!(st.text.matches(TABLE_ANCHOR).count(), 2, "both anchors remain: {:?}", st.text);
            let typed = st.para_ranges().iter().position(|r| &st.text[r.clone()] == "typed");
            let typed = typed.unwrap_or_else(|| panic!("the typed text is a paragraph of its own: {:?}", st.text));
            assert_eq!(st.paras[typed].table, None, "{:?}", st.text);
        }
    }
}
