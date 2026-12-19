use super::{Arc, Story, StoryId, TABLE_ANCHOR, Table};

/// Append `other` to `s` as new paragraphs.
pub(super) fn append_story(s: &mut Story, other: &Story) {
    if s.is_empty() {
        *s = Story { id: s.id, ..other.clone() };
        s.rev = s.rev.wrapping_add(1);
        return;
    }
    let base = s.len();
    s.insert(base, "\n");
    // Copy other's runs with their formats.
    for (r, f) in other.runs() {
        let at = s.len();
        s.insert_with(at, &other.text[r], f.clone());
    }
    let first_new = s.paras.len() - other.paras.len();
    for (k, p) in other.paras.iter().enumerate() {
        if let Some(dst) = s.paras.get_mut(first_new + k) {
            *dst = p.clone();
        }
    }
}

// ---------- tables in stories ----------

impl crate::Document {
    /// The story text edits go to: a cell's story when `cell` is set, else the story itself.
    pub fn text_story(&self, story: StoryId, cell: Option<crate::CellAddr>) -> Option<&Story> {
        let st = self.story(story)?;
        match cell {
            Some(c) if c.table == crate::FOOTNOTE_TABLE => st.note(c.row as u64).map(|n| &n.text),
            Some(c) => st.tables.get(&c.table)?.cell(c.row, c.col).map(|x| &x.text),
            None => Some(st),
        }
    }

    /// Mutable [`Document::text_story`] (a cell edit bumps the containing story's revision).
    pub fn text_story_mut(&mut self, story: StoryId, cell: Option<crate::CellAddr>) -> Option<&mut Story> {
        let st = self.story_mut(story)?;
        match cell {
            Some(c) if c.table == crate::FOOTNOTE_TABLE => st.note_mut(c.row as u64).map(|n| &mut n.text),
            Some(c) => st.table_mut(c.table)?.cell_mut(c.row, c.col).map(|x| &mut x.text),
            None => Some(st),
        }
    }
}

impl Story {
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

    /// Replaces each table with its text, cells separated by tabs and rows by returns, as Convert
    /// Table to Text does; the text takes the format at the table's anchor, and the objects
    /// anchored in its cells stay anchored where their marks land. Returns each replacement in
    /// order as (anchor byte, length of its text), in the text as it was right before that
    /// replacement, so byte ranges kept outside the story can follow.
    pub fn tables_to_text(&mut self) -> Vec<(usize, usize)> {
        let (mut from, mut done) = (0, Vec::new());
        while let Some(i) = self.text.get(from..).and_then(|rest| rest.find(TABLE_ANCHOR)) {
            let a = from + i;
            let table = self.para_table(self.para_at(a)).cloned();
            let text = table.as_ref().map(|t| t.text_with("\t", "\n")).unwrap_or_default();
            let k = self.text[..a].matches(crate::anchored::OBJECT_MARK).count();
            self.replace(a..a + TABLE_ANCHOR.len_utf8(), &text);
            // The text brings the cells' object marks in row order, each with an empty object in
            // its place: the cells' own objects take those places.
            if let Some(t) = &table {
                let objects = t.cells.iter().flat_map(|c| c.text.objects.iter());
                let n = text.matches(crate::anchored::OBJECT_MARK).count();
                for (slot, o) in self.objects.iter_mut().skip(k).take(n).zip(objects) {
                    *slot = Arc::clone(o);
                }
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
    fn fix_captions(&mut self) {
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
