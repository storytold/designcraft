//! Copied tables landing in a document: each cell and table moves from the styles it had where it
//! was copied to the styles of the same names here.

use std::sync::Arc;

use super::table_levels::{region_style, regions_at};
use super::{BASIC_TABLE, CellChain, NO_TABLE_STYLE, Styles, TableStyle, restyle_cell, restyle_table};
use crate::story::Story;
use crate::table::{Cell, RowKind, Table};

/// How the tables anchored in copied text itself land. Tables nested in their cells, and in the
/// text's notes, always land as [`CopiedTables::Whole`].
#[derive(Clone, Copy, Debug)]
pub enum CopiedTables<'a> {
    /// Copied as they are: a cell's region styles are those of its place in the table.
    Whole,
    /// One table cut out of another, whose cells had these region style names there, row by row
    /// ([`Styles::region_names`]). Header or footer rows cut out alone land as body rows.
    CutOut(&'a [Vec<String>]),
    /// Only carriers of cells that go into another table: the caller settles those cells where
    /// they end ([`Styles::copied_chains`]).
    Cells,
}

/// The region style names of each cell of a table: the distinct lists, and each cell's index in
/// them, row by row.
#[derive(Default)]
struct RegionSlots {
    names: Vec<Vec<String>>,
    at: Vec<Option<usize>>,
}

impl RegionSlots {
    /// What `ts` gives the cells of `t`.
    fn of(ts: &TableStyle, t: &Table) -> Self {
        let mut slots = Self::default();
        let mut seen = vec![None; 3 * t.ncols()];
        for (r, c) in t.positions() {
            let slot = regions_at(&mut seen, &mut slots.names, ts, t, r, c);
            slots.at.push(slot);
        }
        slots
    }

    /// The lists `regions`, one per cell.
    fn given(regions: &[Vec<String>]) -> Self {
        let mut slots = Self::default();
        for list in regions {
            let known = slots.names.iter().position(|n| n == list);
            let slot = known.unwrap_or_else(|| {
                slots.names.push(list.clone());
                slots.names.len() - 1
            });
            slots.at.push(Some(slot));
        }
        slots
    }

    fn names(&self, slot: Option<usize>) -> &[String] {
        slot.and_then(|i| self.names.get(i)).map_or(&[], Vec::as_slice)
    }
}

/// The chains of the cells of one landing table, built once per pair of region lists and direct
/// style.
struct Moves<'a> {
    from: &'a Styles,
    to: &'a Styles,
    old: RegionSlots,
    new: RegionSlots,
    built: Vec<Move>,
}

struct Move {
    old_slot: Option<usize>,
    new_slot: Option<usize>,
    old: CellChain,
    new: CellChain,
    /// The two chains hold different styles, so values may move.
    differ: bool,
}

impl Moves<'_> {
    /// The move of cell number `k` (row by row). `None` for a cell that stays as it is: an
    /// unlinked one, and one whose direct style did not come along (its look would go with it).
    fn of(&mut self, k: usize, cell: &Cell) -> Option<&Move> {
        if cell.unlinked {
            return None;
        }
        let direct = cell.direct_style();
        let (old_slot, new_slot) = (self.old.at.get(k).copied().flatten(), self.new.at.get(k).copied().flatten());
        let known = self.built.iter().position(|m| (m.old_slot, m.new_slot) == (old_slot, new_slot) && m.new.direct.as_deref() == direct);
        let i = match known {
            Some(i) => i,
            None => {
                let has = |s: &Styles, name: &str| s.cell.iter().any(|c| c.name == name);
                if direct.is_some_and(|name| has(self.from, name) && !has(self.to, name)) {
                    return None;
                }
                let old = CellChain::of_names(&self.from.cell, self.old.names(old_slot), direct);
                let new = CellChain::of_names(&self.to.cell, self.new.names(new_slot), direct);
                self.built.push(Move { old_slot, new_slot, differ: old.styles != new.styles, old, new });
                self.built.len() - 1
            }
        };
        self.built.get(i)
    }
}

impl Styles {
    /// Moves the tables of copied text `st`, those nested in its cells and in its notes included,
    /// from the styles `from` of the document they were copied from, as it was at the copy, to
    /// these. `from` names swatches as this document does ([`crate::AdoptedStyles::source_styles`]).
    ///
    /// Every linked cell moves from its chain there to its chain here, keeping its own values
    /// ([`restyle_cell`]). A direct style stays direct, with the definition it has here; a cell
    /// without one takes the winning region style of its place. Table options move the same way
    /// ([`restyle_table`]). Unlinked cells stay as they are. So does the look of a table or cell
    /// whose style is in `from` and not here: nothing here could give it back. `top` says how the
    /// tables anchored in `st` itself were copied; one cut out without a body row lands with its
    /// rows as body rows of the same look. True when something changed; text that needs no change
    /// is not touched.
    pub fn land_copied_tables(&self, st: &mut Story, from: &Styles, top: CopiedTables) -> bool {
        // The same catalog: only cells cut out of their table can be in other regions than before.
        if std::ptr::eq(self, from) && !matches!(top, CopiedTables::CutOut(_)) {
            return false;
        }
        let needs = |t: &Table| self.moves_table(t, from, None);
        let top_needs = |t: &Table| match top {
            CopiedTables::Whole => needs(t),
            CopiedTables::CutOut(regions) => t.body_rows().is_empty() || self.moves_table(t, from, Some(regions)),
            CopiedTables::Cells => false,
        };
        let mut changed = false;
        for table in st.tables.values_mut() {
            let nested = table.cells.iter().any(|c| c.text.any_table(&needs));
            let own = top_needs(table);
            if !own && !nested {
                continue;
            }
            let t = Arc::make_mut(table);
            if own {
                let regions = if let CopiedTables::CutOut(regions) = top { Some(regions) } else { None };
                changed |= self.move_table(t, from, regions);
                if regions.is_some() && t.body_rows().is_empty() {
                    self.make_all_rows_body(t);
                    changed = true;
                }
            }
            if nested {
                for c in &mut t.cells {
                    changed |= c.text.edit_tables(&needs, &mut |t| self.move_table(t, from, None));
                }
            }
        }
        for note in st.notes.iter_mut().chain(&mut st.endnotes) {
            if note.text.any_table(&needs) {
                changed |= Arc::make_mut(note).text.edit_tables(&needs, &mut |t| self.move_table(t, from, None));
            }
        }
        changed
    }

    /// Whether [`Self::move_table`] may change `t`.
    fn moves_table(&self, t: &Table, from: &Styles, regions: Option<&[Vec<String>]>) -> bool {
        let (old, new) = (from.table_style_of(t), self.table_style_of(t));
        if old != new {
            return true;
        }
        let mut moves = self.moves(t, from, RegionSlots::of(&new, t), regions);
        t.cells.iter().enumerate().any(|(k, cell)| moves.of(k, cell).is_some_and(|m| m.differ || !m.new.is_style_of(cell)))
    }

    fn move_table(&self, t: &mut Table, from: &Styles, regions: Option<&[Vec<String>]>) -> bool {
        let (old_ts, new_ts) = (from.table_style_of(t), self.table_style_of(t));
        // Read before the options move: they decide which cells are in which region.
        let was = RegionSlots::of(&old_ts, t);
        // A table style that did not come along gives no regions here, and its cells and options
        // keep the values it gave them.
        let stays = !self.knows_table_style(&t.style) && from.knows_table_style(&t.style);
        let mut changed = !stays && old_ts != new_ts && restyle_table(t, &old_ts, &new_ts, true);
        let mut moves = self.moves(t, from, if stays { RegionSlots::default() } else { was }, regions.filter(|_| !stays));
        for (k, cell) in t.cells.iter_mut().enumerate() {
            let Some(m) = moves.of(k, cell) else { continue };
            changed |= m.differ && restyle_cell(cell, &m.old, &m.new, true);
            changed |= !m.new.is_style_of(cell) && m.new.set_style_of(cell);
        }
        changed
    }

    /// Makes every row of `t`, which has header or footer rows alone, a body row that looks as it
    /// did. A linked cell without a direct style takes the header or footer style it had as one,
    /// and its values stay. The alternating row fills and strokes, which leave header and footer
    /// rows alone, skip the header rows from the start and the footer rows from the end, so rows
    /// added next to them on the body's side follow the pattern. A cell with a direct style keeps
    /// it, and what its region style gave it stays as its own values where the body region's style
    /// gives another. Start Row and Keep with Next Row, which layout ignores on header and footer
    /// rows, are cleared.
    fn make_all_rows_body(&self, t: &mut Table) {
        let ts = self.table_style_of(t);
        let was = RegionSlots::of(&ts, t);
        let [header, footer] = [t.header_rows(), t.footer_rows()].map(|n| u32::try_from(n).unwrap_or(u32::MAX));
        for row in &mut t.rows {
            row.kind = RowKind::Body;
            row.start = crate::StartParagraph::Anywhere;
            row.keep_with_next = false;
        }
        let now = RegionSlots::of(&ts, t);
        for (k, cell) in t.cells.iter_mut().enumerate().filter(|(_, cell)| region_derived(cell)) {
            let [was, now] = [&was, &now].map(|slots| region_style(&self.cell, slots.names(slots.at.get(k).copied().flatten())));
            cell.set_style(if was.is_empty() { now } else { was }, was != now && !was.is_empty());
        }
        if let Some(fills) = &mut t.options.alt_rows {
            fills.skip_first = fills.skip_first.saturating_add(header);
            fills.skip_last = fills.skip_last.saturating_add(footer);
        }
        if let Some(strokes) = &mut t.options.row_strokes {
            strokes.skip_first = strokes.skip_first.saturating_add(header);
            strokes.skip_last = strokes.skip_last.saturating_add(footer);
        }
    }

    /// The moves of the cells of `t` from the regions `was` (`regions` instead, when given one
    /// per cell) in `from` to the regions they have here.
    fn moves<'a>(&'a self, t: &Table, from: &'a Styles, was: RegionSlots, regions: Option<&[Vec<String>]>) -> Moves<'a> {
        let old = regions.filter(|r| r.len() == t.cells.len()).map_or(was, RegionSlots::given);
        Moves { from, to: self, old, new: RegionSlots::of(&self.table_style_of(t), t), built: Vec::new() }
    }

    /// Whether `name`, a table's `style`, has a definition here: a style of the catalog, or one of
    /// the built-in ones, which every document has.
    fn knows_table_style(&self, name: &str) -> bool {
        matches!(name, "" | BASIC_TABLE | NO_TABLE_STYLE) || self.table.iter().any(|s| s.name == name)
    }

    /// Whether a linked cell of `t` without a direct style names another style than the winning
    /// region style of its place.
    pub(crate) fn misnames_region_cells(&self, t: &Table) -> bool {
        let slots = RegionSlots::of(&self.table_style_of(t), t);
        t.cells.iter().zip(&slots.at).any(|(cell, slot)| region_derived(cell) && cell.style != region_style(&self.cell, slots.names(*slot)))
    }

    /// Gives every linked cell of `t` without a direct style the name of the winning region style
    /// of its place ("" when none). Values stay. True when a name changed.
    pub(crate) fn name_region_cells(&self, t: &mut Table) -> bool {
        let slots = RegionSlots::of(&self.table_style_of(t), t);
        let mut changed = false;
        for (cell, slot) in t.cells.iter_mut().zip(&slots.at).filter(|(cell, _)| region_derived(cell)) {
            let name = region_style(&self.cell, slots.names(*slot));
            if cell.style != name {
                cell.set_style(name, false);
                changed = true;
            }
        }
        changed
    }
}

fn region_derived(cell: &Cell) -> bool {
    !cell.unlinked && cell.direct_style().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellStyle, NO_TABLE_STYLE};

    /// Text holding a 2 × 2 table on the table style `style`: a body cell as `from` styles it, one
    /// on the direct style "Note", and an unlinked one.
    fn text(from: &Styles, style: &str) -> Story {
        let mut t = Table::new(1, 2, 2, 0, 0, 100.0);
        from.table_style_named(style).apply_to(&mut t, &from.cell);
        t.style = style.into();
        t.cells[1].set_style("Note", true);
        t.cells[1].fill = "Theirs".into();
        t.cells[2].unlinked = true;
        t.cells[2].fill = "Theirs".into();
        let mut st = Story::new(crate::StoryId(1));
        st.tables.insert(1, Arc::new(t));
        st
    }

    fn styles(fill: &str, table: Option<&str>, note: bool) -> Styles {
        let mut s = Styles::default();
        for name in ["Body", "Note"].into_iter().filter(|n| note || *n != "Note") {
            s.cell.push(CellStyle { name: name.into(), fill: Some(fill.into()), ..Default::default() });
        }
        s.table.extend(table.map(|name| TableStyle { name: name.into(), body: Some("Body".into()), ..Default::default() }));
        s
    }

    /// A table lands on a style only where the document has one of its name. Without it, and under
    /// the built-in styles that give no regions, no cell loses the look it came with.
    #[test]
    fn a_style_missing_where_a_table_lands_leaves_its_cells_looking_as_they_did() {
        let from = styles("Theirs", Some("Data"), true);
        // (table style, its name here, whether "Note" is here) → (style and fill of the body
        // cell, fill of the cell on "Note").
        let none = crate::color::swatch::NONE;
        for (style, here, note, body, direct) in [
            ("Data", Some("Data"), true, ("Body", "Ours"), "Ours"),
            ("Data", Some("Data"), false, ("Body", "Ours"), "Theirs"),
            ("Data", None, true, ("", "Theirs"), "Ours"),
            ("Data", None, false, ("", "Theirs"), "Theirs"),
            ("Gone", None, true, ("", none), "Ours"),
            ("", None, true, ("", none), "Ours"),
            (NO_TABLE_STYLE, None, true, ("", none), "Ours"),
        ] {
            let mut st = text(&from, style);
            styles("Ours", here, note).land_copied_tables(&mut st, &from, CopiedTables::Whole);
            let cells = &st.tables[&1].cells;
            let case = format!("{style:?} on {here:?}, Note here: {note}");
            assert_eq!((cells[3].style.as_str(), cells[3].fill.as_str()), body, "{case}");
            assert_eq!((cells[1].direct_style(), cells[1].fill.as_str()), (Some("Note"), direct), "{case}");
            assert_eq!((cells[2].unlinked, cells[2].fill.as_str()), (true, "Theirs"), "{case}: an unlinked cell stays");
        }
    }
}
