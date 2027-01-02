use super::{Arc, Story, StoryId, TABLE_ANCHOR, Table};
use crate::CellAddr;
use crate::endnotes::{ENDNOTE_REF, EditorialNote, NOTE_MARK};
use crate::marks::{PointKind, PointVisitor, document_unique_ids};
use crate::notes::{FOOTNOTE_REF, Footnote};

/// The marks whose payloads [`Story::tables_to_text`] carries out of the cells, in the order it
/// fills them.
const MARKS: [char; 7] =
    [crate::anchored::OBJECT_MARK, FOOTNOTE_REF, ENDNOTE_REF, NOTE_MARK, crate::index::INDEX_MARK, crate::xref::XREF_MARK, crate::xref::ANCHOR_MARK];

/// Gives the `n` places after the first `k` the payloads `from` brings, in order; `take` builds
/// each from the empty place and the payload.
fn fill<'a, T: 'a>(places: &mut [Arc<T>], k: usize, n: usize, from: impl Iterator<Item = &'a Arc<T>>, take: impl Fn(&Arc<T>, &Arc<T>) -> Arc<T>) {
    for (place, payload) in places.iter_mut().skip(k).take(n).zip(from) {
        *place = take(place, payload);
    }
}

/// A payload that moves as it is.
fn same<T>(_: &Arc<T>, payload: &Arc<T>) -> Arc<T> {
    Arc::clone(payload)
}

/// Append `other` to `s` as new paragraphs. Tables anchored in `other` come along with their ids,
/// which are unique in the tree both stories belong to; so do its marker payloads, as
/// [`Story::append_story`] carries them (anchored objects keep their item ids and caption links).
pub(super) fn append_story(s: &mut Story, other: &Story) {
    if s.is_empty() {
        *s = Story { id: s.id, ..other.clone() };
        s.rev = s.rev.wrapping_add(1);
        return;
    }
    let base = s.len();
    s.insert(base, "\n");
    let start = s.len();
    for (id, t) in &other.tables {
        s.tables.insert(*id, Arc::clone(t));
    }
    // Copy other's runs with their formats, fixing tables up once their paragraphs point at them
    // (an earlier fix-up would drop the tables nothing references yet).
    for (r, f) in other.runs() {
        let at = s.len();
        s.insert_with_raw(at, &other.text[r], f.clone());
    }
    // The copy gave other's markers blank payloads at the end of each list: replace them with
    // other's own.
    struct DropBlanks<'a> {
        s: &'a mut Story,
        other: &'a Story,
    }
    impl PointVisitor for DropBlanks<'_> {
        fn visit<K: PointKind>(&mut self) {
            let m = self.other.text.matches(K::CHAR).count();
            let list = K::list_mut(self.s);
            list.truncate(list.len().saturating_sub(m));
        }
    }
    crate::for_each_point_kind!(DropBlanks { s: &mut *s, other });
    s.append_points(other);
    let first_new = s.paras.len() - other.paras.len();
    for (k, p) in other.paras.iter().enumerate() {
        if let Some(dst) = s.paras.get_mut(first_new + k) {
            *dst = p.clone();
        }
    }
    let claims: Vec<(usize, u64)> = other
        .paras
        .iter()
        .zip(other.para_ranges())
        .filter_map(|(p, r)| {
            let id = p.table?;
            Some((start + r.start + other.text[r.clone()].find(TABLE_ANCHOR)?, id))
        })
        .collect();
    s.fix_tables_with(&claims);
    s.rev = s.rev.wrapping_add(1);
}

/// A story with `text` and, for each marker kind, a payload per marker in text order: the
/// payloads of the cell markers each piece `(offset in text, cell story, range in it)` copied,
/// blanks for markers elsewhere (separators). Only for [`Story::adopt_points`], which reads the
/// text and the payload lists.
fn cell_points(text: String, pieces: &[(usize, &Story, std::ops::Range<usize>)]) -> Story {
    struct V<'a> {
        src: Story,
        pieces: &'a [(usize, &'a Story, std::ops::Range<usize>)],
    }
    impl PointVisitor for V<'_> {
        fn visit<K: PointKind>(&mut self) {
            let text = &self.src.text;
            if !text.contains(K::CHAR) {
                return;
            }
            let blank = || K::blanks(&self.src, 1).pop().map(Arc::new);
            let mut list = Vec::new();
            let mut done = 0;
            // The last piece's cell story, where its range ended and the markers before that end:
            // a cell's pieces come in order, so each counts only from where the one before ended.
            let mut prev: Option<(&Story, usize, usize)> = None;
            for (at, st, r) in self.pieces {
                let gap = text.get(done..*at).map_or(0, |g| g.matches(K::CHAR).count());
                list.extend((0..gap).filter_map(|_| blank()));
                let lo = match prev {
                    Some((p, end, n)) if std::ptr::eq(p, *st) && end <= r.start => n + st.text[end..r.start].matches(K::CHAR).count(),
                    _ => st.text[..r.start].matches(K::CHAR).count(),
                };
                let n = st.text[r.clone()].matches(K::CHAR).count();
                // A damaged cell may hold fewer payloads than markers.
                list.extend((lo..lo + n).filter_map(|k| K::list(st).get(k).cloned().or_else(blank)));
                prev = Some((*st, r.end, lo + n));
                done = at + r.len();
            }
            let gap = text.get(done..).map_or(0, |g| g.matches(K::CHAR).count());
            list.extend((0..gap).filter_map(|_| blank()));
            *K::list_mut(&mut self.src) = list;
        }
    }
    let mut v = V { src: Story { text, ..Story::new(StoryId(0)) }, pieces };
    crate::for_each_point_kind!(v);
    v.src
}

impl Table {
    /// Gives the marks in the cells, in row order, what the same marks hold in `src`, the slice
    /// ([`Story::extract`]) of the text the cells were cut from ([`Table::from_strings`]). Anchors
    /// keep their ids, which references name; notes keep the ids their places in the cells got.
    /// Anchored objects stay empty: an image and the object that is its caption may go to different
    /// cells, and a caption link may not leave its text.
    /// A kind with more or fewer marks in the cells than in `src` keeps its empty payloads: a
    /// separator held some of its marks, so their order no longer tells which is which.
    pub fn adopt_marks(&mut self, src: &Story) {
        struct V<'a> {
            table: &'a mut Table,
            src: &'a Story,
        }
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                if K::CHAR == crate::anchored::OBJECT_MARK {
                    return;
                }
                let marks = |st: &Story| st.text.matches(K::CHAR).count();
                let n = marks(self.src);
                if n == 0 || self.table.cells.iter().map(|c| marks(&c.text)).sum::<usize>() != n {
                    return;
                }
                let places = self.table.cells.iter_mut().flat_map(|c| K::list_mut(&mut c.text));
                for (place, held) in places.zip(K::list(self.src)) {
                    *place = if document_unique_ids::<K>() { Arc::clone(held) } else { Arc::new(K::adopt(held, (**place).clone())) };
                }
            }
        }
        crate::for_each_point_kind!(V { table: self, src });
    }
}

// ---------- tables in stories ----------

impl crate::Document {
    /// The story text edits go to: a cell's story when `cell` is set (its table anywhere in the
    /// story's tree), else the story itself.
    pub fn text_story(&self, story: StoryId, cell: Option<CellAddr>) -> Option<&Story> {
        let st = self.story(story)?;
        match cell {
            Some(c) if c.table == crate::FOOTNOTE_TABLE => st.note(c.row as u64).map(|n| &n.text),
            Some(c) => st.find_table(c.table)?.cell(c.row, c.col).map(|x| &x.text),
            None => Some(st),
        }
    }

    /// Give every table nested in `table`'s cells an id from [`crate::Document::alloc`] that is
    /// free in story `story`'s tree, with their caption paragraphs: copied cells pasted into that
    /// tree must not share ids with the tables they were copied from.
    pub fn fresh_cell_table_ids(&mut self, story: StoryId, table: &mut Table) {
        let mut alloc = || loop {
            let id = self.alloc();
            if self.story(story).is_none_or(|st| st.find_table(id).is_none()) {
                break id;
            }
        };
        for c in &mut table.cells {
            c.text.fresh_table_ids(&mut alloc);
        }
    }

    /// Mutable [`Document::text_story`] (a cell edit bumps the revision of every story on the
    /// way to the cell).
    pub fn text_story_mut(&mut self, story: StoryId, cell: Option<CellAddr>) -> Option<&mut Story> {
        let st = self.story_mut(story)?;
        match cell {
            Some(c) if c.table == crate::FOOTNOTE_TABLE => st.note_mut(c.row as u64).map(|n| &mut n.text),
            Some(c) => st.find_table_mut(c.table)?.cell_mut(c.row, c.col).map(|x| &mut x.text),
            None => Some(st),
        }
    }

    /// Give tables whose id repeats within one story's tree a fresh id (the first in anchor
    /// order keeps its id), as well as tables whose id is [`crate::FOOTNOTE_TABLE`], which cell
    /// addresses reserve for footnote text, or [`crate::MAX_NEXT_ID`], which the counter would
    /// have to pass to stay clear of it. Keeps [`Document::alloc`] past every table id within its
    /// range so a new table never takes one in use. Fresh ids stay below
    /// [`crate::MAX_NEXT_ID`]: past it they wrap to the first id free in the story's tree.
    /// Documents read from files run this; it changes nothing in a file without such ids.
    /// Returns how many tables were renumbered.
    pub fn repair_table_ids(&mut self) -> usize {
        let mut top = 0;
        for st in self.stories.values() {
            // Ids past the allocator's range are left alone, as for items.
            walk_tables(st, 1, &mut |t| {
                if t.id < crate::MAX_NEXT_ID {
                    top = top.max(t.id);
                }
            });
        }
        self.next_id = self.next_id.max(top);
        let mut next = self.id_base();
        let mut high = 0;
        let mut changed = 0;
        for st in self.stories.values_mut() {
            if duplicate_tables(st).is_empty() {
                continue;
            }
            let mut used = std::collections::HashSet::new();
            walk_tables(st, 1, &mut |t| {
                used.insert(t.id);
            });
            changed += Arc::make_mut(st).repair_table_ids(&mut || {
                // `used` holds fewer ids than the range, so this finds a free one after wrapping.
                loop {
                    next = if next >= crate::MAX_NEXT_ID - 1 { 1 } else { next + 1 };
                    if used.insert(next) {
                        high = high.max(next);
                        return next;
                    }
                }
            });
        }
        self.next_id = self.next_id.max(high);
        changed
    }

    /// Makes the cells of every table of a document just read from a file, nested tables included,
    /// say how they got their styles. In a file without [`crate::Document::cell_style_direct`],
    /// direct styles are told only by their names, so [`crate::Cell::style_direct`] is inferred
    /// from those ([`crate::Styles::infer_direct_styles`]). In every file, region cells then take
    /// their names ([`Self::name_region_cells`], whose result this returns).
    pub fn settle_read_cell_styles(&mut self) -> Vec<Arc<Story>> {
        let styles = Arc::clone(&self.styles);
        if !self.cell_style_direct {
            for st in self.stories.values_mut().filter(|st| st.any_table(&|_| true)) {
                Arc::make_mut(st).edit_tables(&|_| true, &mut |t| {
                    styles.infer_direct_styles(t);
                    true
                });
            }
            self.cell_style_direct = true;
        }
        self.name_region_cells()
    }

    /// Gives every linked cell without a direct style, in every table of the document, nested ones
    /// included, the name of its winning region style ("" when none). Values stay, and so does
    /// [`Story::rev`], since nothing a reader of the story sees changes. Returns the stories in
    /// which names changed, as they were before.
    pub fn name_region_cells(&mut self) -> Vec<Arc<Story>> {
        let styles = Arc::clone(&self.styles);
        let misnamed = |t: &Table| styles.misnames_region_cells(t);
        let mut before = Vec::new();
        for st in self.stories.values_mut().filter(|st| st.any_table(&misnamed)) {
            before.push(Arc::clone(st));
            Arc::make_mut(st).edit_tables(&misnamed, &mut |t| styles.name_region_cells(t));
        }
        before
    }
}

/// Tables anchored in `st`'s text, in anchor order, each once (at its first anchoring paragraph):
/// a damaged file can name one table in many paragraphs, and a walk must not descend into it
/// again for each.
fn anchored(st: &Story) -> impl Iterator<Item = (usize, u64)> + '_ {
    let mut seen = std::collections::HashSet::new();
    st.paras.iter().enumerate().filter_map(move |(pi, p)| p.table.filter(|id| st.tables.contains_key(id) && seen.insert(*id)).map(|id| (pi, id)))
}

/// Visit every table in `st`'s tree, depth first in anchor order; `depth` is the depth of the
/// tables anchored in `st`.
fn walk_tables(st: &Story, depth: usize, f: &mut impl FnMut(&Table)) {
    for (_, id) in anchored(st) {
        let Some(t) = st.tables.get(&id) else { continue };
        f(t);
        if depth < super::TABLE_LOOKUP_DEPTH {
            for c in &t.cells {
                walk_tables(&c.text, depth + 1, f);
            }
        }
    }
}

/// `(table, cell index)` steps from `st` to the story anchoring table `id`: `st` itself when it
/// anchors `id`, else depth first in anchor order; `depth` is the depth of the tables anchored in
/// `st`.
fn table_path(st: &Story, id: u64, depth: usize, path: &mut Vec<(u64, usize)>) -> bool {
    if st.tables.contains_key(&id) && st.paras.iter().any(|p| p.table == Some(id)) {
        return true;
    }
    if depth >= super::TABLE_LOOKUP_DEPTH {
        return false;
    }
    for (_, tid) in anchored(st) {
        let Some(t) = st.tables.get(&tid) else { continue };
        for (ci, c) in t.cells.iter().enumerate() {
            path.push((tid, ci));
            if table_path(&c.text, id, depth + 1, path) {
                return true;
            }
            path.pop();
        }
    }
    false
}

/// A step to a nested story: the anchoring paragraph's index and the cell's index.
type ParaStep = (usize, usize);

/// Every table in `st`'s tree whose id an earlier one in anchor order already has, or whose id is
/// [`crate::FOOTNOTE_TABLE`] or [`crate::MAX_NEXT_ID`]: the steps to the story anchoring it and its
/// paragraph there.
fn duplicate_tables(st: &Story) -> Vec<(Vec<ParaStep>, usize)> {
    fn walk(st: &Story, depth: usize, seen: &mut std::collections::HashSet<u64>, path: &mut Vec<ParaStep>, out: &mut Vec<(Vec<ParaStep>, usize)>) {
        for (pi, id) in anchored(st) {
            if !seen.insert(id) || id == crate::FOOTNOTE_TABLE || id == crate::MAX_NEXT_ID {
                out.push((path.clone(), pi));
            }
            if depth >= super::TABLE_LOOKUP_DEPTH {
                continue;
            }
            let Some(t) = st.tables.get(&id) else { continue };
            for (ci, c) in t.cells.iter().enumerate() {
                path.push((pi, ci));
                walk(&c.text, depth + 1, seen, path, out);
                path.pop();
            }
        }
    }
    let mut out = Vec::new();
    walk(st, 1, &mut std::collections::HashSet::new(), &mut Vec::new(), &mut out);
    out
}

/// Give every table anchored in `st`, and every table inside them, a fresh id from `alloc`.
fn fresh_ids(st: &mut Story, alloc: &mut impl FnMut() -> u64, depth: usize) {
    if st.tables.is_empty() {
        return;
    }
    let order: Vec<u64> = st.paras.iter().filter_map(|p| p.table).chain(st.tables.keys().copied()).collect();
    let mut old = std::mem::take(&mut st.tables);
    let mut ids = std::collections::HashMap::new();
    for id in order {
        let Some(mut t) = old.remove(&id) else { continue };
        let new = alloc();
        let tm = Arc::make_mut(&mut t);
        tm.id = new;
        if depth < super::TABLE_LOOKUP_DEPTH {
            for c in &mut tm.cells {
                fresh_ids(&mut c.text, alloc, depth + 1);
            }
        }
        ids.insert(id, new);
        st.tables.insert(new, t);
    }
    for p in &mut st.paras {
        p.table = p.table.map(|id| ids.get(&id).copied().unwrap_or(id));
        // Caption paragraphs follow their table to its new id.
        p.caption_of = p.caption_of.map(|id| ids.get(&id).copied().unwrap_or(id));
    }
    st.rev = st.rev.wrapping_add(1);
}

/// Table ids not in use in one story's tree, for tables brought into it without a document to
/// allocate from (paste and threading).
pub(crate) struct FreeTableIds {
    used: std::collections::HashSet<u64>,
    next: u64,
}

impl FreeTableIds {
    pub(crate) fn of(st: &Story) -> Self {
        let mut used = std::collections::HashSet::new();
        walk_tables(st, 1, &mut |t| {
            used.insert(t.id);
        });
        let next = crate::ids::next_local_id(used.iter().copied());
        // Cell addresses reserve this id for footnote text.
        used.insert(crate::FOOTNOTE_TABLE);
        FreeTableIds { used, next }
    }

    pub(crate) fn take(&mut self) -> u64 {
        // An allocated set cannot hold every u64 id, so this finds a gap.
        while self.used.contains(&self.next) {
            self.next = self.next.checked_add(1).unwrap_or(1);
        }
        let id = self.next;
        self.used.insert(id);
        self.next = self.next.checked_add(1).unwrap_or(1);
        id
    }
}

impl Story {
    /// The table `id` anywhere in this story's tree (its text, its cells, the cells of tables in
    /// them), depth first in anchor order. Tables deeper than [`super::TABLE_LOOKUP_DEPTH`] are
    /// not found.
    pub fn find_table(&self, id: u64) -> Option<&Table> {
        self.table_host(id)?.tables.get(&id).map(|t| &**t)
    }

    /// Mutable [`Story::find_table`]: unshares only the stories and tables on the way to the
    /// table and bumps each of those stories' revisions, so the composition of this story is
    /// redone.
    pub fn find_table_mut(&mut self, id: u64) -> Option<&mut Table> {
        self.table_host_mut(id)?.tables.get_mut(&id).map(Arc::make_mut)
    }

    /// The story in this story's tree that anchors table `id` (this story, or a cell's story).
    pub fn table_host(&self, id: u64) -> Option<&Story> {
        let mut path = Vec::new();
        if !table_path(self, id, 1, &mut path) {
            return None;
        }
        let mut st = self;
        for (tid, ci) in path {
            st = &st.tables.get(&tid)?.cells.get(ci)?.text;
        }
        Some(st)
    }

    /// Mutable [`Story::table_host`], unsharing and bumping the revision of only the stories and
    /// tables on the way, as [`Story::find_table_mut`] does.
    pub fn table_host_mut(&mut self, id: u64) -> Option<&mut Story> {
        let mut path = Vec::new();
        if !table_path(self, id, 1, &mut path) {
            return None;
        }
        let mut st = self;
        st.rev = st.rev.wrapping_add(1);
        for (tid, ci) in path {
            st = &mut Arc::make_mut(st.tables.get_mut(&tid)?).cells.get_mut(ci)?.text;
            st.rev = st.rev.wrapping_add(1);
        }
        Some(st)
    }

    /// Where table `id` is anchored: `Some(None)` in this story's own text, `Some(Some(cell))` in
    /// a cell of a table of this story's tree, `None` when no such table is found.
    pub fn table_parent(&self, id: u64) -> Option<Option<CellAddr>> {
        let mut path = Vec::new();
        if !table_path(self, id, 1, &mut path) {
            return None;
        }
        let Some(&(tid, ci)) = path.last() else { return Some(None) };
        let nc = self.find_table(tid)?.ncols().max(1);
        Some(Some(CellAddr { table: tid, row: ci / nc, col: ci % nc }))
    }

    /// Whether table `id` takes Start Row: only a table anchored in this story's own text moves
    /// rows to another column or frame. A nested table is set inside its cell, and layout
    /// ignores a start option there.
    pub fn takes_row_start(&self, id: u64) -> bool {
        self.table_parent(id) == Some(None)
    }

    /// The table anchored in this story's own text that holds table `id` (`id` itself when it is
    /// anchored there): where a nested table is on the page.
    pub fn outer_table(&self, id: u64) -> Option<u64> {
        let mut path = Vec::new();
        table_path(self, id, 1, &mut path).then(|| path.first().map_or(id, |&(tid, _)| tid))
    }

    /// How deep table `id` is nested: 1 for a table in this story's own text, 2 for one in its
    /// cell, and so on.
    pub fn table_depth(&self, id: u64) -> Option<usize> {
        let mut path = Vec::new();
        table_path(self, id, 1, &mut path).then_some(path.len() + 1)
    }

    /// The deepest nesting of the tables in this story's tree, 0 without tables (up to
    /// [`super::TABLE_LOOKUP_DEPTH`]).
    pub fn table_tree_depth(&self) -> usize {
        fn walk(st: &Story, depth: usize) -> usize {
            let mut most = 0;
            for (_, id) in anchored(st) {
                most = most.max(depth);
                let Some(t) = st.tables.get(&id) else { continue };
                if depth < super::TABLE_LOOKUP_DEPTH {
                    for c in &t.cells {
                        most = most.max(walk(&c.text, depth + 1));
                    }
                }
            }
            most
        }
        walk(self, 1)
    }

    /// Whether the tables nested in `copy`'s cells stay within [`super::MAX_TABLE_NESTING`] when
    /// those cells go into table `table` of this story's tree (pasted over its cells or as new
    /// tracks); `copy` itself is not inserted, so it adds no level.
    pub fn cells_nest_within_limit(&self, table: u64, copy: &Table) -> bool {
        let deep = copy.cells.iter().map(|c| c.text.table_tree_depth()).max().unwrap_or(0);
        deep == 0 || self.table_depth(table).is_none_or(|d| d + deep <= super::MAX_TABLE_NESTING)
    }

    /// Give every table in this story's tree a new id from `alloc`, rewriting the paragraphs that
    /// anchor them (a pasted copy must not share ids with the tables it was copied from).
    pub fn fresh_table_ids(&mut self, alloc: &mut impl FnMut() -> u64) {
        fresh_ids(self, alloc, 1);
    }

    /// Renumber, with ids from `alloc`, every table whose id an earlier table in this story's
    /// tree (in anchor order) already has, and every table whose id is
    /// [`crate::FOOTNOTE_TABLE`] or [`crate::MAX_NEXT_ID`]. Returns how many were renumbered.
    pub fn repair_table_ids(&mut self, alloc: &mut impl FnMut() -> u64) -> usize {
        let dups = duplicate_tables(self);
        'dups: for (path, pi) in &dups {
            let mut st: &mut Story = self;
            st.rev = st.rev.wrapping_add(1);
            for &(api, ci) in path {
                let Some(tid) = st.paras.get(api).and_then(|p| p.table) else { continue 'dups };
                let Some(t) = st.tables.get_mut(&tid) else { continue 'dups };
                let Some(c) = Arc::make_mut(t).cells.get_mut(ci) else { continue 'dups };
                st = &mut c.text;
                st.rev = st.rev.wrapping_add(1);
            }
            let Some(old) = st.paras.get(*pi).and_then(|p| p.table) else { continue };
            let Some(mut t) = st.tables.remove(&old) else { continue };
            let new = alloc();
            Arc::make_mut(&mut t).id = new;
            st.tables.insert(new, t);
            st.paras[*pi].table = Some(new);
            // The table's caption paragraphs are in the story that anchors it.
            for p in &mut st.paras {
                if p.caption_of == Some(old) {
                    p.caption_of = Some(new);
                }
            }
        }
        dups.len()
    }

    /// Visit this story and every text inside it: table cells, footnotes and endnotes.
    pub fn for_each_text(&self, f: &mut impl FnMut(&Story)) {
        f(self);
        for t in self.tables.values() {
            for c in &t.cells {
                c.text.for_each_text(f);
            }
        }
        for n in self.notes.iter().chain(&self.endnotes) {
            n.text.for_each_text(f);
        }
    }

    /// Visit this story and every text inside it (table cells, footnotes), mutably. Endnotes are
    /// left out: callers that change them visit `endnotes` themselves.
    pub fn for_each_text_mut(&mut self, f: &mut impl FnMut(&mut Story)) {
        f(self);
        for t in self.tables.values_mut() {
            for c in &mut std::sync::Arc::make_mut(t).cells {
                c.text.for_each_text_mut(f);
            }
        }
        for n in &mut self.notes {
            std::sync::Arc::make_mut(n).text.for_each_text_mut(f);
        }
    }

    /// Whether `f` holds for a table in this story, in the texts of its tables' cells or in its
    /// footnotes and endnotes.
    pub(crate) fn any_table(&self, f: &impl Fn(&Table) -> bool) -> bool {
        self.tables.values().any(|t| f(t) || t.cells.iter().any(|c| c.text.any_table(f)))
            || self.notes.iter().chain(&self.endnotes).any(|n| n.text.any_table(f))
    }

    /// Runs `edit` on each table `wants` holds for, of those [`Self::any_table`] visits. Tables
    /// and notes without one stay shared. True when an `edit` returned true.
    pub(crate) fn edit_tables(&mut self, wants: &impl Fn(&Table) -> bool, edit: &mut impl FnMut(&mut Table) -> bool) -> bool {
        let mut changed = false;
        for table in self.tables.values_mut() {
            let (own, nested) = (wants(table), table.cells.iter().any(|c| c.text.any_table(wants)));
            if !own && !nested {
                continue;
            }
            let t = Arc::make_mut(table);
            changed |= own && edit(t);
            if nested {
                for c in &mut t.cells {
                    changed |= c.text.edit_tables(wants, edit);
                }
            }
        }
        for note in self.notes.iter_mut().chain(&mut self.endnotes).filter(|n| n.text.any_table(wants)) {
            changed |= Arc::make_mut(note).text.edit_tables(wants, edit);
        }
        changed
    }

    /// The table whose anchor paragraph is `pi`.
    pub fn para_table(&self, pi: usize) -> Option<&Arc<Table>> {
        self.tables.get(&self.paras.get(pi)?.table?)
    }

    /// The table of paragraph `pi` when the paragraph is only the table's anchor (and its
    /// separator).
    pub fn lone_table(&self, pi: usize) -> Option<&Arc<Table>> {
        let table = self.para_table(pi)?;
        let r = self.para_ranges().get(pi)?.clone();
        self.text[r].chars().eq([TABLE_ANCHOR]).then_some(table)
    }

    /// Byte offset of a table's anchor character.
    pub fn table_anchor(&self, id: u64) -> Option<usize> {
        let pi = self.paras.iter().position(|p| p.table == Some(id))?;
        let r = self.para_ranges().get(pi)?.clone();
        self.text[r.clone()].find(TABLE_ANCHOR).map(|k| r.start + k)
    }

    /// Replaces each table with its text, cells separated by tabs and rows by returns, as Convert
    /// Table to Text does; the text takes the format at the table's anchor, and the objects,
    /// notes, index references, cross-references and anchors in its cells stay with their marks.
    /// Returns each replacement in order as (anchor byte, length of its text), in the text as it
    /// was right before that replacement, so byte ranges kept outside the story can follow. Tables nested in the cells become text
    /// first, so their text comes along.
    pub fn tables_to_text(&mut self) -> Vec<(usize, usize)> {
        self.tables_to_text_at(1)
    }

    /// [`Story::tables_to_text`] for a story whose tables are `depth` deep. Tables nested deeper
    /// than [`super::TABLE_LOOKUP_DEPTH`] are dropped with their text, as lookups don't reach them.
    fn tables_to_text_at(&mut self, depth: usize) -> Vec<(usize, usize)> {
        let (mut from, mut done) = (0, Vec::new());
        while let Some(i) = self.text.get(from..).and_then(|rest| rest.find(TABLE_ANCHOR)) {
            let a = from + i;
            let mut table = self.para_table(self.para_at(a)).cloned();
            if let Some(t) = table.as_mut().filter(|t| t.cells.iter().any(|c| !c.text.tables.is_empty())) {
                for c in &mut Arc::make_mut(t).cells {
                    if depth >= super::TABLE_LOOKUP_DEPTH {
                        c.text.tables.clear();
                    }
                    c.text.tables_to_text_at(depth + 1);
                }
            }
            let text = table.as_ref().map(|t| t.text_with("\t", "\n")).unwrap_or_default();
            let k = MARKS.map(|m| self.text[..a].matches(m).count());
            self.replace(a..a + TABLE_ANCHOR.len_utf8(), &text);
            // The text brings the cells' marks in row order, each with an empty object, note,
            // reference or anchor in its place: the cells' own take those places. Notes keep the
            // ids their places got, which are unique in this story; anchors keep their own ids,
            // which cross-references name.
            if let Some(t) = &table {
                let n = MARKS.map(|m| text.matches(m).count());
                let cells = || t.cells.iter().map(|c| &c.text);
                let note = |s: &Arc<Footnote>, o: &Arc<Footnote>| Arc::new(Footnote { id: s.id, text: o.text.clone() });
                fill(&mut self.objects, k[0], n[0], cells().flat_map(|c| &c.objects), same);
                fill(&mut self.notes, k[1], n[1], cells().flat_map(|c| &c.notes), note);
                fill(&mut self.endnotes, k[2], n[2], cells().flat_map(|c| &c.endnotes), note);
                fill(&mut self.editorial, k[3], n[3], cells().flat_map(|c| &c.editorial), |s, o| {
                    Arc::new(EditorialNote { id: s.id, ..EditorialNote::clone(o) })
                });
                fill(&mut self.index_refs, k[4], n[4], cells().flat_map(|c| &c.index_refs), same);
                fill(&mut self.xrefs, k[5], n[5], cells().flat_map(|c| &c.xrefs), same);
                fill(&mut self.anchors, k[6], n[6], cells().flat_map(|c| &c.anchors), same);
            }
            from = a + text.len();
            done.push((a, text.len()));
        }
        done
    }

    /// The table anchored at or right before byte `pos` (a caret next to the anchor).
    pub fn table_at(&self, pos: usize) -> Option<u64> {
        let pi = self.para_at(pos);
        self.paras.get(pi)?.table
    }

    /// Mutable table (copy-on-write); bumps the story revision.
    pub fn table_mut(&mut self, id: u64) -> Option<&mut Table> {
        let t = self.tables.get_mut(&id)?;
        self.rev = self.rev.wrapping_add(1);
        Some(Arc::make_mut(t))
    }

    /// Where a table inserted at the caret `pos` goes. At the captioned edge of another table's
    /// anchor paragraph (its start with a caption before, its end with one after) that is past the
    /// caption, so the caption stays next to its table; elsewhere it is `pos`.
    pub fn table_insert_point(&self, pos: usize) -> usize {
        let pi = self.para_at(pos);
        let Some((id, t)) = self.paras.get(pi).and_then(|p| p.table).and_then(|id| Some((id, self.tables.get(&id)?))) else { return pos };
        let ranges = self.para_ranges();
        let Some(r) = ranges.get(pi) else { return pos };
        let run = self.caption_paras(id);
        match t.options.caption_position {
            crate::CaptionPosition::Before if pos == r.start => run.first().and_then(|&i| ranges.get(i)).map_or(pos, |c| c.start),
            crate::CaptionPosition::After if pos == r.end => run.last().and_then(|&i| ranges.get(i)).map_or(pos, |c| c.end),
            _ => pos,
        }
    }

    /// Convert Table to Text: replace table `id`'s anchor with its cells' text, cells joined by
    /// `col` and rows by `row`, a cell's paragraph breaks as spaces. Tables anchored in the cells
    /// move into this story with their ids, each anchored in a paragraph of its own. Marker
    /// payloads come along as a paste carries them: anchored objects keep their item ids and
    /// caption links, notes and anchors get ids free in this story. Returns the anchor's byte
    /// offset and the length of the text that replaced it.
    pub fn table_to_text(&mut self, id: u64, col: &str, row: &str) -> Option<(usize, usize)> {
        let a = self.table_anchor(id)?;
        let t = Arc::clone(self.tables.get(&id)?);
        let mut out = String::new();
        let mut moved: Vec<(usize, Arc<Table>)> = Vec::new();
        // Cell text copied into `out`: (offset in `out`, cell story, byte range in it).
        let mut pieces: Vec<(usize, &Story, std::ops::Range<usize>)> = Vec::new();
        // A moved table's caption paragraphs, each its own paragraph: (start in `out`, table id).
        let mut captions: Vec<(usize, u64)> = Vec::new();
        // A moved table's anchor ends its paragraph: whatever follows starts a new one.
        let mut break_next = false;
        let push = |out: &mut String, break_next: &mut bool, s: &str| -> usize {
            if s.is_empty() {
                return out.len();
            }
            if std::mem::take(break_next) && !s.starts_with('\n') {
                out.push('\n');
            }
            out.push_str(s);
            out.len() - s.len()
        };
        for r in 0..t.nrows() {
            for c in 0..t.ncols() {
                let sep = if c > 0 {
                    col
                } else if r > 0 {
                    row
                } else {
                    ""
                };
                push(&mut out, &mut break_next, sep);
                let Some(cell) = t.cell(r, c) else { continue };
                let st = &cell.text;
                let caption_of: std::collections::HashMap<usize, u64> =
                    st.tables.keys().flat_map(|&tid| st.caption_paras(tid).into_iter().map(move |i| (i, tid))).collect();
                let mut prev_own = false;
                for (k, pr) in st.para_ranges().into_iter().enumerate() {
                    let piece = &st.text[pr.clone()];
                    let nested =
                        st.paras.get(k).and_then(|p| p.table).and_then(|tid| Some((Arc::clone(st.tables.get(&tid)?), piece.find(TABLE_ANCHOR)?)));
                    let caption = caption_of.get(&k).copied();
                    // A moved table and its caption paragraphs keep paragraphs of their own.
                    let own = nested.is_some() || caption.is_some();
                    if k > 0 && !prev_own && !own {
                        push(&mut out, &mut break_next, " ");
                    }
                    prev_own = own;
                    if let Some(tid) = caption {
                        // A paragraph before it ended, even an empty caption paragraph.
                        if std::mem::take(&mut break_next) || (!out.is_empty() && !out.ends_with('\n')) {
                            out.push('\n');
                        }
                        captions.push((a + out.len(), tid));
                        // Its markers' payloads come along, as the cell's other text's do.
                        pieces.push((out.len(), st, pr.clone()));
                        out.push_str(piece);
                        break_next = true;
                        continue;
                    }
                    let Some((nt, at)) = nested else {
                        let o = push(&mut out, &mut break_next, piece);
                        pieces.push((o, st, pr));
                        continue;
                    };
                    let o = push(&mut out, &mut break_next, &piece[..at]);
                    pieces.push((o, st, pr.start..pr.start + at));
                    if std::mem::take(&mut break_next) || (!out.is_empty() && !out.ends_with('\n')) {
                        out.push('\n');
                    }
                    moved.push((a + out.len(), nt));
                    out.push(TABLE_ANCHOR);
                    break_next = true;
                    let rest = pr.start + at + TABLE_ANCHOR.len_utf8()..pr.end;
                    let o = push(&mut out, &mut break_next, &st.text[rest.clone()]);
                    pieces.push((o, st, rest));
                }
            }
        }
        let src = cell_points(out.clone(), &pieces);
        // The anchor is alone in its paragraph, so the text starts and ends at paragraph bounds.
        self.replace(a..a + TABLE_ANCHOR.len_utf8(), &out);
        self.adopt_points(a, &src);
        if !moved.is_empty() {
            let mut free = None;
            let mut claims = Vec::new();
            let mut renamed = std::collections::HashMap::new();
            for (at, mut nt) in moved {
                // Ids are unique in the tree; a damaged file may still repeat one.
                if self.tables.contains_key(&nt.id) {
                    let old = nt.id;
                    Arc::make_mut(&mut nt).id = free.get_or_insert_with(|| FreeTableIds::of(self)).take();
                    renamed.insert(old, nt.id);
                }
                claims.push((at, nt.id));
                self.tables.insert(nt.id, nt);
            }
            for (at, tid) in captions {
                let pi = self.para_at(at);
                if let Some(p) = self.paras.get_mut(pi) {
                    p.caption_of = Some(renamed.get(&tid).copied().unwrap_or(tid));
                }
            }
            self.fix_tables_with(&claims);
            self.rev = self.rev.wrapping_add(1);
        }
        Some((a, out.len()))
    }

    /// Insert `table` at `pos`, giving its anchor its own paragraph. Returns the anchor's byte offset.
    pub fn insert_table(&mut self, pos: usize, table: Table) -> usize {
        let pos = crate::story::floor_char_boundary(&self.text, pos.min(self.len()));
        let pi = self.para_at(pos);
        let prange = self.para_ranges()[pi].clone();
        // An empty caption paragraph keeps its own paragraph: the anchor goes on the side away from
        // that caption's table.
        let empty_caption = prange
            .is_empty()
            .then(|| self.paras.get(pi).and_then(|p| p.caption_of))
            .flatten()
            .and_then(|id| self.tables.get(&id))
            .map(|t| t.options.caption_position);
        let mut s = String::new();
        if pos > prange.start || empty_caption == Some(crate::CaptionPosition::After) {
            s.push('\n');
        }
        let anchor = pos + s.len();
        s.push(TABLE_ANCHOR);
        if !self.text[pos..].starts_with('\n') || empty_caption == Some(crate::CaptionPosition::Before) {
            s.push('\n');
        }
        let id = table.id;
        self.tables.insert(id, Arc::new(table));
        // Insert the text first (fix-up would drop an unreferenced table), then point the paragraph at it.
        self.insert_raw(pos, &s);
        let api = self.para_at(anchor);
        self.paras[api].table = Some(id);
        self.fix_tables();
        self.rev = self.rev.wrapping_add(1);
        anchor
    }

    /// Keep paragraphs and tables consistent after an edit: a paragraph keeps its table only if it
    /// still contains an anchor character, every table is referenced once, and tables nobody
    /// references are dropped. An anchor that shares a table's paragraph with another anchor gets
    /// a paragraph of its own again, so a table paragraph always holds exactly one anchor.
    pub(crate) fn fix_tables(&mut self) {
        self.fix_tables_with(&[]);
    }

    /// [`Story::fix_tables`] for an edit that knows which table an anchor belongs to: `claims` are
    /// `(anchor byte offset, table id)` pairs that win over the paragraphs' table ids (a paragraph
    /// names one table, so merging two anchor paragraphs would otherwise lose one). Every other
    /// table takes the first unclaimed anchor of its paragraph. Returns the byte offsets, before
    /// the fix-up, where it inserted paragraph returns.
    pub(crate) fn fix_tables_with(&mut self, claims: &[(usize, u64)]) -> Vec<usize> {
        if self.tables.is_empty() && self.paras.iter().all(|p| p.table.is_none() && p.caption_of.is_none()) {
            return Vec::new();
        }
        let mut owner = std::collections::BTreeMap::new();
        let mut used = std::collections::HashSet::new();
        for &(at, id) in claims {
            if self.text.get(at..).is_some_and(|t| t.starts_with(TABLE_ANCHOR))
                && self.tables.contains_key(&id)
                && !owner.contains_key(&at)
                && used.insert(id)
            {
                owner.insert(at, id);
            }
        }
        let ranges = self.para_ranges();
        for (p, r) in self.paras.iter().zip(&ranges) {
            let Some(id) = p.table.filter(|id| self.tables.contains_key(id) && !used.contains(id)) else { continue };
            let free = self.text[r.clone()].match_indices(TABLE_ANCHOR).map(|(k, _)| r.start + k).find(|at| !owner.contains_key(at));
            if let Some(at) = free {
                used.insert(id);
                owner.insert(at, id);
            }
        }
        // A paragraph holding a table's anchor and other anchors is split before each later anchor.
        let mut splits = Vec::new();
        for r in &ranges {
            let anchors: Vec<usize> = self.text[r.clone()].match_indices(TABLE_ANCHOR).map(|(k, _)| r.start + k).collect();
            if anchors.len() > 1 && anchors.iter().any(|at| owner.contains_key(at)) {
                splits.extend(anchors.into_iter().skip(1));
            }
        }
        for &at in splits.iter().rev() {
            self.insert_raw(at, "\n");
        }
        // Each owned anchor, moved past the returns inserted before it, names its paragraph's table.
        let owner: std::collections::BTreeMap<usize, u64> =
            owner.into_iter().map(|(at, id)| (at + splits.partition_point(|&s| s <= at), id)).collect();
        let ranges = self.para_ranges();
        for (p, r) in self.paras.iter_mut().zip(ranges) {
            p.table = owner.range(r).next().map(|(_, &id)| id);
        }
        self.tables.retain(|id, _| used.contains(id));
        self.fix_captions();
        splits
    }

    /// Clear `caption_of` on every paragraph outside its table's caption run (the table is gone, or
    /// the paragraph was moved or cut away from the anchor paragraph).
    pub(crate) fn fix_captions(&mut self) {
        if self.paras.iter().all(|p| p.caption_of.is_none()) {
            return;
        }
        let mut keep = vec![false; self.paras.len()];
        for (anchor, p) in self.paras.iter().enumerate() {
            if let Some(id) = p.table
                && let Some(t) = self.tables.get(&id)
            {
                for i in self.caption_run(anchor, id, t.options.caption_position) {
                    keep[i] = true;
                }
            }
        }
        for (p, keep) in self.paras.iter_mut().zip(keep) {
            if !keep {
                p.caption_of = None;
            }
        }
    }

    /// The paragraphs flagged as table `id`'s caption that are contiguous with its anchor paragraph
    /// `anchor` on the `position` side.
    fn caption_run(&self, anchor: usize, id: u64, position: crate::CaptionPosition) -> std::ops::Range<usize> {
        let flagged = |i: usize| self.paras.get(i).is_some_and(|p| p.caption_of == Some(id) && p.table.is_none());
        match position {
            crate::CaptionPosition::Before => {
                let mut first = anchor;
                while first > 0 && flagged(first - 1) {
                    first -= 1;
                }
                first..anchor
            }
            crate::CaptionPosition::After => {
                let mut end = anchor + 1;
                while flagged(end) {
                    end += 1;
                }
                anchor + 1..end
            }
        }
    }

    /// The indices, ascending, of table `table`'s caption paragraphs: the flagged run beside its
    /// anchor paragraph. Empty when the table has no caption or is not in this story.
    pub fn caption_paras(&self, table: u64) -> Vec<usize> {
        let Some(t) = self.tables.get(&table) else { return Vec::new() };
        let Some(anchor) = self.paras.iter().position(|p| p.table == Some(table)) else { return Vec::new() };
        self.caption_run(anchor, table, t.options.caption_position).collect()
    }

    /// What typing a return at caret `pos` does to a table caption, read before the typing. Returns
    /// the caption's position when the caret is at its outer end; pass it to
    /// [`Story::finish_caption_typing`] after inserting. A return at the outer end of a caption
    /// (the end of the last `after` paragraph, the start of the first `before` one) makes paragraphs
    /// without the flag, so the user can type past the caption. A return between a table's anchor
    /// and its caption makes caption paragraphs, so the caption stays next to its table: this marks
    /// the anchor paragraph, the new paragraphs copy the mark, and the table fix-up clears it from
    /// the anchor paragraph again.
    pub fn prepare_caption_typing(&mut self, pos: usize) -> Option<crate::CaptionPosition> {
        let pi = self.para_at(pos);
        let r = self.para_ranges().get(pi)?.clone();
        let (at_start, at_end) = (pos == r.start, pos == r.end);
        let p = self.paras.get(pi)?;
        if let Some(id) = p.table {
            let before = self.tables.get(&id)?.options.caption_position == crate::CaptionPosition::Before;
            if ((before && at_start) || (!before && at_end)) && !self.caption_paras(id).is_empty() {
                self.paras[pi].caption_of = Some(id);
            }
            return None;
        }
        let id = p.caption_of?;
        let position = self.tables.get(&id)?.options.caption_position;
        let run = self.caption_paras(id);
        let outer = match position {
            crate::CaptionPosition::Before => at_start && run.first() == Some(&pi),
            crate::CaptionPosition::After => at_end && run.last() == Some(&pi),
        };
        outer.then_some(position)
    }

    /// Clear the caption flag on the paragraphs that typing `inserted` at `at` made past the outer
    /// end of a caption (see [`Story::prepare_caption_typing`]).
    pub fn finish_caption_typing(&mut self, position: crate::CaptionPosition, at: usize, inserted: &str) {
        let returns = inserted.bytes().filter(|b| *b == b'\n').count();
        if returns == 0 {
            return;
        }
        let pi = self.para_at(at);
        // A split keeps the text before the caret in paragraph `pi`; the new paragraphs are the
        // empty part on the caption's outer side.
        let new = match position {
            crate::CaptionPosition::Before => pi..pi + returns,
            crate::CaptionPosition::After => pi + 1..pi + 1 + returns,
        };
        for p in self.paras.get_mut(new).into_iter().flatten() {
            p.caption_of = None;
        }
    }

    /// Check table invariants (part of [`Story::check`]).
    pub(crate) fn check_tables(&self) -> Result<(), String> {
        let ranges = self.para_ranges();
        let mut used = std::collections::HashSet::new();
        for (pi, p) in self.paras.iter().enumerate() {
            let Some(id) = p.table else { continue };
            let t = self.tables.get(&id).ok_or_else(|| format!("story {}: paragraph {pi} points at missing table {id}", self.id.0))?;
            if t.id != id {
                return Err(format!("story {}: table key {id} != id {}", self.id.0, t.id));
            }
            if self.text[ranges[pi].clone()].matches(TABLE_ANCHOR).count() != 1 {
                return Err(format!("story {}: table {id} paragraph must hold exactly one anchor", self.id.0));
            }
            if !used.insert(id) {
                return Err(format!("story {}: table {id} anchored twice", self.id.0));
            }
            t.check()?;
        }
        if used.len() != self.tables.len() {
            return Err(format!("story {}: {} tables but {} anchored", self.id.0, self.tables.len(), used.len()));
        }
        Ok(())
    }
}
