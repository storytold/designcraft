//! Formatting levels of a table: which values of a cell or table come from its styles and which
//! are local overrides, and moving a cell or table from one set of styles to another.
//!
//! A cell resolves, highest first: its own values (overrides), its direct cell style, the region
//! cell styles of its table style (header/footer rows, then left/right column, then body rows).
//! A table resolves: its own options (overrides), then its table style.

use super::{BASIC_TABLE, CellAttr, CellStyle, NO_CELL_STYLE, NO_TABLE_STYLE, Styles, TableAttr, TableStyle, resolve_cell_style};
use crate::table::{AltFills, Cell, RowKind, Table, TableOptions};

/// The resolved cell styles that format one cell, lowest precedence first: the region styles its
/// table style gives it, then its direct style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellChain {
    /// Resolved through their based-on chains; a region naming a missing style is left out.
    pub styles: Vec<CellStyle>,
    /// The name of the direct style, when the cell has one (`styles` ends with it).
    pub direct: Option<String>,
}

impl CellChain {
    /// The chain of the cell at row `r`, column `c` of `t` under the resolved table style `ts`
    /// (from [`Styles::table_style_of`]) and the cell style catalog `cells`, with `direct` as the
    /// cell's style name. `direct` counts as a direct style when non-empty and not the name of the
    /// winning (last) region style or a region name missing from `cells`. An `unlinked` cell has an
    /// empty chain.
    pub fn build(cells: &[CellStyle], ts: &TableStyle, t: &Table, r: usize, c: usize, direct: &str, unlinked: bool) -> Self {
        if unlinked {
            return Self::default();
        }
        let names = ts.region_styles(t, r, c);
        let mut styles = region_chain(cells, &names);
        let direct = direct_style(cells, &names, direct).map(str::to_string);
        if let Some(name) = &direct {
            styles.push(resolve_cell_style(cells, name));
        }
        Self { styles, direct }
    }

    /// The chain the cell at `r`, `c` of `t` has now: its table's style, its `style` and `unlinked`.
    pub fn of_cell(styles: &Styles, t: &Table, r: usize, c: usize) -> Self {
        let Some(cell) = t.cell(r, c) else { return Self::default() };
        Self::build(&styles.cell, &styles.table_style_of(t), t, r, c, &cell.style, cell.unlinked)
    }

    /// The name of the winning region style (the last region style), if any.
    pub fn region(&self) -> Option<&str> {
        let regions = self.styles.len().saturating_sub(usize::from(self.direct.is_some()));
        self.styles.get(regions.checked_sub(1)?).map(|s| s.name.as_str())
    }

    /// The chain as one style: each style laid over the ones before it.
    fn layered(&self) -> CellStyle {
        let mut out = CellStyle::default();
        for s in &self.styles {
            out.layer(s);
        }
        out
    }

    /// The attributes any style of the chain defines, in vocabulary order.
    pub fn defined(&self) -> Vec<CellAttr> {
        self.layered().defined()
    }

    /// `Cell::default()` attribute values with each style's defined attributes applied in order.
    /// Text, spans, graphic, rotation and diagonal are those of a new cell.
    pub fn expected(&self) -> Cell {
        let mut cell = Cell::default();
        self.layered().apply_only(&mut cell, &CellAttr::ALL);
        cell
    }

    /// The attributes the chain defines where `cell` holds another value than [`Self::expected`],
    /// in vocabulary order. `paragraphStyle` is an override when any paragraph has another style
    /// than the chain's paragraph style.
    pub fn overrides(&self, cell: &Cell) -> Vec<CellAttr> {
        self.layered().differs(cell)
    }
}

/// The region styles `names` that are in the catalog `cells`, resolved: a region naming a missing
/// style formats nothing.
fn region_chain(cells: &[CellStyle], names: &[String]) -> Vec<CellStyle> {
    names.iter().filter(|name| cells.iter().any(|s| &s.name == *name)).map(|name| resolve_cell_style(cells, name)).collect()
}

/// `style` when it is a direct style of a cell under the region styles `names`: not empty, not
/// [None] and not the winning region style. A cell carrying the name of a region style missing
/// from `cells` (a file written before the catalog check) got it from the region too.
fn direct_style<'a>(cells: &[CellStyle], names: &[String], style: &'a str) -> Option<&'a str> {
    let in_catalog = |name: &str| cells.iter().any(|s| s.name == name);
    let winning = names.iter().rev().find(|n| in_catalog(n));
    let is_region = winning.is_some_and(|w| w == style) || (!in_catalog(style) && names.iter().any(|n| n == style));
    (!style.is_empty() && style != NO_CELL_STYLE && !is_region).then_some(style)
}

/// Moves `cell` from `old` to `new`. Overrides are, when `keep`, the attributes `old` or `new`
/// defines where the cell holds another value than under `old` (a new cell's value for what `old`
/// leaves open), else none: own formatting on an unstyled attribute stays too. Every attribute `old` or `new` defines that is not an override takes its expected
/// value under `new` (a new cell's value when `new` leaves it open); overrides keep the cell's
/// value. On an overridden edge only the stroke attributes the cell holds its own values for
/// keep them; the rest move. Paragraph styles are set per paragraph; character and paragraph
/// overrides inside the text stay. `cell.style` and `cell.unlinked` are left to the caller. True
/// when a value changed.
pub fn restyle_cell(cell: &mut Cell, old: &CellChain, new: &CellChain, keep: bool) -> bool {
    let blank = Cell::default();
    let to = new.layered();
    let from = cell_base(&old.layered(), &to, &blank);
    let overrides = if keep { from.differs(cell) } else { Vec::new() };
    let mut changed = false;
    for a in CellAttr::ALL {
        if !(from.sets(a) || to.sets(a)) {
            continue;
        }
        if !overrides.contains(&a) {
            changed |= from.move_attr(&to, a, cell, &blank, true);
        } else if a == CellAttr::ParagraphStyle {
            changed |= move_paragraph_styles(&from, &to, cell, &blank);
        } else if let Some((from, to)) = from.keeping_overrides(&to, a, cell) {
            changed |= from.move_attr(&to, a, cell, &blank, false);
        }
    }
    changed
}

/// For a cell whose paragraphs override the paragraph style: the paragraphs on `from`'s paragraph
/// style take `to`'s (a new cell's where a style leaves it open); the others keep their own.
fn move_paragraph_styles(from: &CellStyle, to: &CellStyle, cell: &mut Cell, blank: &Cell) -> bool {
    let open = || blank.text.paras.first().map(|p| p.style.clone()).unwrap_or_default();
    let (old, new) = (from.paragraph_style.clone().unwrap_or_else(open), to.paragraph_style.clone().unwrap_or_else(open));
    if old == new {
        return false;
    }
    let mut changed = false;
    for p in cell.text.paras.iter_mut().filter(|p| p.style == old) {
        p.style = new.clone();
        changed = true;
    }
    if changed {
        cell.text.rev = cell.text.rev.wrapping_add(1);
    }
    changed
}

/// `old` with each attribute `new` defines and `old` leaves open set to `blank`'s value: what a
/// cell under `old` holds without own formatting, so own values on those attributes read as
/// overrides. The paragraph style is left out: a cell's paragraphs carry one from typing, which
/// is not cell formatting.
fn cell_base(old: &CellStyle, new: &CellStyle, blank: &Cell) -> CellStyle {
    let attrs: Vec<CellAttr> = CellAttr::ALL.into_iter().filter(|&a| a != CellAttr::ParagraphStyle).collect();
    let mut base = CellStyle::default();
    base.redefine_from(new, blank, &attrs);
    base.layer(old);
    base
}

/// [`cell_base`] for table options.
fn table_base(old: &TableStyle, new: &TableStyle, blank: &TableOptions) -> TableStyle {
    let mut t = Table { id: 0, rows: Vec::new(), columns: Vec::new(), cells: Vec::new(), options: blank.clone(), style: String::new() };
    // No fills reads as a zero-count pattern, so only the parts of a fill pattern `new` sets are taken.
    for fills in [&mut t.options.alt_rows, &mut t.options.alt_cols] {
        fills.get_or_insert(AltFills { first: 0, next: 0, ..AltFills::default() });
    }
    let mut base = TableStyle::default();
    base.redefine_from(new, &t, &TableAttr::ALL);
    base.layer(old);
    base
}

/// The table options the resolved table style `ts` defines where `t` holds another value than
/// `TableOptions::default()` with `ts` applied, in vocabulary order.
pub fn table_overrides(ts: &TableStyle, t: &Table) -> Vec<TableAttr> {
    ts.differs(t)
}

/// [`restyle_cell`] for table options: moves `t` from the resolved table style `old` to `new`.
/// On an overridden border side or fill or stroke pattern only the attributes `t` holds its own
/// values for keep them; a fill pattern that paints like `old`'s keeps its own counts, colours
/// and tints too. Cells and `t.style` are left as they are. True when a value changed.
pub fn restyle_table(t: &mut Table, old: &TableStyle, new: &TableStyle, keep: bool) -> bool {
    let blank = TableOptions::default();
    let old = &table_base(old, new, &blank);
    let overrides: Vec<TableAttr> = if keep { TableAttr::ALL.into_iter().filter(|&a| old.holds_own(a, t)).collect() } else { Vec::new() };
    let mut changed = false;
    for a in TableAttr::ALL {
        if !(old.sets(a) || new.sets(a)) {
            continue;
        }
        if !overrides.contains(&a) {
            changed |= old.move_attr(new, a, t, &blank, true);
        } else if let Some((from, to)) = old.keeping_overrides(new, a, t) {
            changed |= from.move_attr(&to, a, t, &blank, false);
        }
    }
    changed
}

/// Moves every cell of `t`, covered cells of merged regions included (merging keeps their
/// formatting for an unmerge to show), from the chains under (`old_cells`, `old_ts`) to the
/// chains under (`new_cells`, `new_ts`) with [`restyle_cell`], each cell keeping its direct
/// style, or dropping it when `clear_cell_styles`. A cell's `style` ends as its direct style,
/// else the new winning region style ("" when none). `clear_cell_styles` also clears `unlinked`;
/// otherwise unlinked cells are not touched. Table options are not touched (see
/// [`restyle_table`]). True when a cell changed.
pub fn restyle_table_cells(
    t: &mut Table,
    old_cells: &[CellStyle],
    old_ts: &TableStyle,
    new_cells: &[CellStyle],
    new_ts: &TableStyle,
    keep: bool,
    clear_cell_styles: bool,
) -> bool {
    let mut changed = false;
    for (r, c) in t.positions() {
        let Some(cell) = t.cell(r, c) else { continue };
        if cell.unlinked && !clear_cell_styles {
            continue;
        }
        let old = CellChain::build(old_cells, old_ts, t, r, c, &cell.style, cell.unlinked);
        let direct = if clear_cell_styles { "" } else { old.direct.as_deref().unwrap_or_default() };
        let new = CellChain::build(new_cells, new_ts, t, r, c, direct, false);
        let style = new.direct.as_deref().or(new.region()).unwrap_or_default().to_string();
        let Some(cell) = t.cell_mut(r, c) else { continue };
        changed |= restyle_cell(cell, &old, &new, keep);
        if cell.style != style {
            cell.style = style;
            changed = true;
        }
        if cell.unlinked {
            cell.unlinked = false;
            changed = true;
        }
    }
    changed
}

/// Marks a cell's `style` carries while [`Styles::keep_region_styles`] runs an edit: the prefix,
/// then the index of the cell's entry in [`RegionMarks::marks`].
const REGION_MARK: &str = "\u{0}region:";

/// What the cells marked for [`Styles::keep_region_styles`] had before the edit.
struct RegionMarks {
    /// The distinct lists of region style names the marked cells had.
    regions: Vec<Vec<String>>,
    /// Per mark: the cell's `style`, its index in `regions`, and its chain.
    marks: Vec<(String, usize, CellChain)>,
}

/// The region style names of the cell at `r`, `c` of `t` under `ts`, as an index into `regions`.
/// They depend only on the row's kind and the column, so each pair is looked up once (`seen`,
/// three slots per column).
fn regions_at(seen: &mut [Option<usize>], regions: &mut Vec<Vec<String>>, ts: &TableStyle, t: &Table, r: usize, c: usize) -> Option<usize> {
    let kind = match t.rows.get(r)?.kind {
        RowKind::Header => 0,
        RowKind::Body => 1,
        RowKind::Footer => 2,
    };
    let slot = seen.get_mut(kind * t.ncols() + c)?;
    if slot.is_none() {
        let names = ts.region_styles(t, r, c);
        *slot = Some(regions.iter().position(|n| *n == names).unwrap_or_else(|| {
            regions.push(names);
            regions.len() - 1
        }));
    }
    *slot
}

impl CellChain {
    /// The chain of a cell under the region styles `names` with the direct style `direct`.
    fn of_names(cells: &[CellStyle], names: &[String], direct: Option<&str>) -> Self {
        let mut styles = region_chain(cells, names);
        styles.extend(direct.map(|name| resolve_cell_style(cells, name)));
        Self { styles, direct: direct.map(str::to_string) }
    }
}

impl Styles {
    /// Runs `edit`, a change of `t`'s rows, columns or options, and keeps every linked cell on the
    /// region styles of the position it ends at. A cell whose style came from a region (no direct
    /// style) takes the winning region style there; a direct style stays above the new regions.
    /// Either way the cell's values move to its new chain, its own values staying as overrides
    /// ([`restyle_cell`] with keep). Unlinked cells stay as they are; a cell the edit copies
    /// follows like the cell it copies. `edit` must not read or set cell styles: they hold marks
    /// while it runs.
    pub fn keep_region_styles<T>(&self, t: &mut Table, edit: impl FnOnce(&mut Table) -> T) -> T {
        let marks = self.mark_region_cells(t);
        let out = edit(t);
        if let Some(marks) = marks {
            self.settle_region_cells(t, marks);
        }
        out
    }

    /// Sets the `style` of every linked cell of `t` to a mark. `None` when the table style gives
    /// no region styles (no cell can change region) or a cell already holds a mark.
    fn mark_region_cells(&self, t: &mut Table) -> Option<RegionMarks> {
        let ts = self.table_style_of(t);
        let any_region = [&ts.body, &ts.header, &ts.footer, &ts.left_column, &ts.right_column]
            .into_iter()
            .any(|r| r.as_deref().is_some_and(|n| n != NO_CELL_STYLE));
        if !any_region || t.cells.iter().any(|c| c.style.starts_with(REGION_MARK)) {
            return None;
        }
        let mut seen = vec![None; 3 * t.ncols()];
        let mut marks = RegionMarks { regions: Vec::new(), marks: Vec::new() };
        for (r, c) in t.positions() {
            let Some(i) = regions_at(&mut seen, &mut marks.regions, &ts, t, r, c) else { continue };
            let Some(cell) = t.cell_mut(r, c).filter(|cell| !cell.unlinked) else { continue };
            let k = match marks.marks.iter().position(|(style, j, _)| *j == i && *style == cell.style) {
                Some(k) => k,
                None => {
                    let names = &marks.regions[i];
                    let chain = CellChain::of_names(&self.cell, names, direct_style(&self.cell, names, &cell.style));
                    marks.marks.push((cell.style.clone(), i, chain));
                    marks.marks.len() - 1
                }
            };
            cell.style = format!("{REGION_MARK}{k}");
        }
        Some(marks)
    }

    /// Gives each marked cell of `t` its style back. A cell whose region styles changed moves to
    /// the new ones: a style that came from a region becomes the winning region style there (""
    /// when none).
    fn settle_region_cells(&self, t: &mut Table, marks: RegionMarks) {
        let ts = self.table_style_of(t);
        let mut seen = vec![None; 3 * t.ncols()];
        let mut regions = Vec::new();
        // The new chain per (mark, new region list).
        let mut chains: Vec<(usize, usize, CellChain)> = Vec::new();
        for (r, c) in t.positions() {
            let Some(k) = t.cell(r, c).and_then(|cell| cell.style.strip_prefix(REGION_MARK)?.parse::<usize>().ok()) else { continue };
            let Some((style, i, old)) = marks.marks.get(k) else { continue };
            let j = regions_at(&mut seen, &mut regions, &ts, t, r, c);
            let Some(cell) = t.cell_mut(r, c) else { continue };
            let Some(j) = j.filter(|&j| regions[j] != marks.regions[*i]) else {
                cell.style = style.clone();
                continue;
            };
            let at = chains.iter().position(|(m, n, _)| (*m, *n) == (k, j)).unwrap_or_else(|| {
                chains.push((k, j, CellChain::of_names(&self.cell, &regions[j], old.direct.as_deref())));
                chains.len() - 1
            });
            let new = &chains[at].2;
            restyle_cell(cell, old, new, true);
            cell.style = new.direct.as_deref().or(new.region()).unwrap_or_default().to_string();
        }
    }

    /// The resolved table style `t` uses: "" is [Basic Table]; [No table style] (a broken link)
    /// is a style that sets nothing and gives no region styles.
    pub fn table_style_of(&self, t: &Table) -> TableStyle {
        self.table_style_named(&t.style)
    }

    /// [`Self::table_style_of`] for a table whose `style` is `name`.
    pub fn table_style_named(&self, name: &str) -> TableStyle {
        match name {
            "" => self.resolve_table_style(BASIC_TABLE),
            NO_TABLE_STYLE => TableStyle { name: NO_TABLE_STYLE.into(), ..TableStyle::default() },
            name => self.resolve_table_style(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_naming_a_missing_style_is_not_a_direct_style() {
        let t = Table::new(1, 2, 2, 0, 0, 100.0);
        let ts = TableStyle { name: "Grid".into(), body: Some("Pending".into()), ..Default::default() };
        let chain = CellChain::build(&[], &ts, &t, 0, 0, "Pending", false);
        assert_eq!(chain.direct, None);
        assert!(chain.styles.is_empty());
        let shaded = CellStyle { name: "Shaded".into(), ..Default::default() };
        let direct = CellChain::build(&[shaded], &ts, &t, 0, 0, "Shaded", false);
        assert_eq!(direct.direct.as_deref(), Some("Shaded"), "a style in the catalog stays direct");
    }

    #[test]
    fn a_style_change_moves_paragraphs_on_the_old_paragraph_style_and_keeps_the_others() {
        let para = crate::story::ParaFormat { style: "A".into(), ..Default::default() };
        let mut cell = Cell { text: crate::story::Story::with_text(crate::ids::StoryId(1), "one\ntwo", para), ..Cell::default() };
        assert_eq!(cell.text.paras.len(), 2);
        cell.text.paras[1].style = "Custom".into();
        let chain = |name: &str, ps: &str| CellChain {
            styles: vec![CellStyle { name: name.into(), paragraph_style: Some(ps.into()), ..Default::default() }],
            direct: Some(name.into()),
        };
        restyle_cell(&mut cell, &chain("CA", "A"), &chain("CB", "B"), true);
        let styles: Vec<&str> = cell.text.paras.iter().map(|p| p.style.as_str()).collect();
        assert_eq!(styles, ["B", "Custom"], "the paragraph on A follows the style; the one on its own style stays");
    }
}
