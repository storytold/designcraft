use super::{Arc, Story, StoryId, TABLE_ANCHOR, Table};
use crate::CellAddr;
use crate::marks::{PointKind, PointVisitor};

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
        let mut next = self.next_id;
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
        }
        dups.len()
    }

    /// Visit this story and every text inside it (table cells, footnotes), mutably.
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
                let mut prev_table = false;
                for (k, pr) in st.para_ranges().into_iter().enumerate() {
                    let piece = &st.text[pr.clone()];
                    let nested =
                        st.paras.get(k).and_then(|p| p.table).and_then(|tid| Some((Arc::clone(st.tables.get(&tid)?), piece.find(TABLE_ANCHOR)?)));
                    if k > 0 && !prev_table && nested.is_none() {
                        push(&mut out, &mut break_next, " ");
                    }
                    prev_table = nested.is_some();
                    let Some((nt, at)) = nested else {
                        let o = push(&mut out, &mut break_next, piece);
                        pieces.push((o, st, pr));
                        continue;
                    };
                    let o = push(&mut out, &mut break_next, &piece[..at]);
                    pieces.push((o, st, pr.start..pr.start + at));
                    if !out.is_empty() && !out.ends_with('\n') {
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
            for (at, mut nt) in moved {
                // Ids are unique in the tree; a damaged file may still repeat one.
                if self.tables.contains_key(&nt.id) {
                    Arc::make_mut(&mut nt).id = free.get_or_insert_with(|| FreeTableIds::of(self)).take();
                }
                claims.push((at, nt.id));
                self.tables.insert(nt.id, nt);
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
        let pstart = self.para_ranges()[pi].start;
        let mut s = String::new();
        if pos > pstart {
            s.push('\n');
        }
        let anchor = pos + s.len();
        s.push(TABLE_ANCHOR);
        if !self.text[pos..].starts_with('\n') {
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
        if self.tables.is_empty() && self.paras.iter().all(|p| p.table.is_none()) {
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
        splits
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
