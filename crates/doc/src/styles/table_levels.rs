//! Formatting levels of a table: which values of a cell or table come from its styles and which
//! are local overrides, and moving a cell or table from one set of styles to another.
//!
//! A cell resolves, highest first: its own values (overrides), its direct cell style, the region
//! cell styles of its table style (header/footer rows, then left/right column, then body rows).
//! A table resolves: its own options (overrides), then its table style.

use std::collections::BTreeMap;

use super::table_attrs::same_stroke;
use super::{BASIC_TABLE, CellAttr, CellStrokeAttrs, CellStyle, NO_CELL_STYLE, NO_TABLE_STYLE, Styles, TableAttr, TableStyle, resolve_cell_style};
use crate::CellRange;
use crate::table::{AltFills, Cell, CellStroke, RowKind, Table, TableOptions};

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
    /// cell's direct style ("" and [None] are none). An `unlinked` cell has an empty chain.
    pub fn build(cells: &[CellStyle], ts: &TableStyle, t: &Table, r: usize, c: usize, direct: Option<&str>, unlinked: bool) -> Self {
        if unlinked {
            return Self::default();
        }
        Self::of_names(cells, &ts.region_styles(t, r, c), direct)
    }

    /// The chain the cell at `r`, `c` of `t` has now: its table's style, its direct style
    /// ([`Cell::direct_style`]) and `unlinked`.
    pub fn of_cell(styles: &Styles, t: &Table, r: usize, c: usize) -> Self {
        let Some(cell) = t.cell(r, c) else { return Self::default() };
        Self::build(&styles.cell, &styles.table_style_of(t), t, r, c, cell.direct_style(), cell.unlinked)
    }

    /// The chain of a cell under the region style names `names` (lowest first, as
    /// [`TableStyle::region_styles`] gives them) with the direct style `direct` ("" and [None] are
    /// none), resolved in the catalog `cells`.
    pub fn of_names(cells: &[CellStyle], names: &[String], direct: Option<&str>) -> Self {
        let direct = direct.filter(|name| !name.is_empty() && *name != NO_CELL_STYLE);
        let mut styles = region_chain(cells, names);
        styles.extend(direct.map(|name| resolve_cell_style(cells, name)));
        Self { styles, direct: direct.map(str::to_string) }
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

/// The winning one of the region styles `names` (lowest first): the last that is in the catalog
/// `cells`, "" when none is.
pub(super) fn region_style<'a>(cells: &[CellStyle], names: &'a [String]) -> &'a str {
    names.iter().rev().find(|name| cells.iter().any(|s| &s.name == *name)).map_or("", String::as_str)
}

/// Whether a cell whose `style` does not say how it got it (a file written before
/// [`Cell::style_direct`]) holds a direct style under the region styles `names`: `style` is not
/// empty, not [None] and not the winning region style. A cell carrying the name of a region style
/// missing from `cells` (a file written before the catalog check) got it from the region too.
fn inferred_direct(cells: &[CellStyle], names: &[String], style: &str) -> bool {
    let in_catalog = |name: &str| cells.iter().any(|s| s.name == name);
    let is_region = region_style(cells, names) == style || (!in_catalog(style) && names.iter().any(|n| n == style));
    !style.is_empty() && style != NO_CELL_STYLE && !is_region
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
/// otherwise unlinked cells are not touched, but for the edges [`clear_edge_copies`] settles when
/// `keep` is false. Table options are not touched (see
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
    let before = (!keep).then(|| t.clone());
    let mut changed = false;
    for (r, c) in t.positions() {
        let Some(cell) = t.cell(r, c) else { continue };
        if cell.unlinked && !clear_cell_styles {
            continue;
        }
        let old = CellChain::build(old_cells, old_ts, t, r, c, cell.direct_style(), cell.unlinked);
        let direct = if clear_cell_styles { None } else { old.direct.as_deref() };
        let new = CellChain::build(new_cells, new_ts, t, r, c, direct, false);
        let Some(cell) = t.cell_mut(r, c) else { continue };
        changed |= restyle_cell(cell, &old, &new, keep);
        changed |= new.set_style_of(cell);
        if cell.unlinked {
            cell.unlinked = false;
            changed = true;
        }
    }
    if let Some(before) = before.filter(|_| changed) {
        let positions = t.positions();
        clear_edge_copies((old_cells, old_ts), (new_cells, new_ts), &before, t, positions);
    }
    changed
}

/// What `cell`'s styles give it: a new cell's values with those of its chain at `(r, c)` of `t`,
/// from the cell style catalog and resolved table style `styles`.
fn given(styles: (&[CellStyle], &TableStyle), t: &Table, cell: &Cell, (r, c): (usize, usize)) -> Cell {
    CellChain::build(styles.0, styles.1, t, r, c, cell.direct_style(), cell.unlinked).expected()
}

/// The attributes at which `stroke` has the value `given` has.
fn at_given(stroke: &CellStroke, given: &CellStroke) -> CellStrokeAttrs {
    let all = CellStrokeAttrs::from_stroke(given);
    all.without(&all.differing_from(stroke))
}

/// `cell`'s edge `i` becomes that of `from`.
fn take_edge(cell: &mut Cell, i: usize, from: &Cell) {
    cell.strokes[i] = from.strokes[i].clone();
    cell.stroke_defined[i] = from.stroke_defined[i];
    cell.stroke_priorities[i] = from.stroke_priorities[i];
    cell.border_overrides[i] = from.border_overrides[i];
}

/// The end of a clear of overrides or undefined attributes, which made `t` from `before` in the
/// cells at `cleared`. An edit of an edge between two cells is stored in both, so the clear goes
/// on in the facing cell: at every attribute where the cleared edge now has what its cell's styles
/// give, the copy takes what the facing cell's own styles give. The other attributes, which the
/// clear leaves in place, stay on both. With none of those left the edit is gone, and its priority
/// with it.
///
/// `old` and `new` are the cell style catalog and resolved table style of `before` and `t`.
pub fn clear_edge_copies(
    old: (&[CellStyle], &TableStyle),
    new: (&[CellStyle], &TableStyle),
    before: &Table,
    t: &mut Table,
    cleared: impl IntoIterator<Item = (usize, usize)>,
) {
    let owners = before.owners();
    // Collected first, so the order of the cells doesn't matter: the attributes each edge gives
    // up, and whether the edit is gone.
    let mut gives_up: BTreeMap<(usize, usize), [(CellStrokeAttrs, bool); 4]> = BTreeMap::new();
    for at in cleared {
        let (Some(was), Some(now)) = (before.cell(at.0, at.1), t.cell(at.0, at.1)) else { continue };
        let supplied = |cell: &Cell, i: usize| (cell.stroke_priorities[i], cell.stroke_defined[i], cell.border_overrides[i]);
        let changed = (0..4).filter(|&i| supplied(was, i) != supplied(now, i) || !same_stroke(&was.strokes[i], &now.strokes[i]));
        let changed: Vec<usize> = changed.collect();
        if changed.is_empty() {
            continue;
        }
        let (gave, gives) = (given(old, before, was, at), given(new, t, now, at));
        for i in changed {
            let cleared = at_given(&now.strokes[i], &gives.strokes[i]);
            let gone = same_stroke(&now.strokes[i], &gives.strokes[i]);
            for (at, i) in edge_copies(old, before, &owners, at, i, &gave.strokes[i]).into_iter().chain([(at, i)]) {
                let edge = &mut gives_up.entry(at).or_default()[i];
                edge.0.merge(&cleared);
                edge.1 |= gone;
            }
        }
    }
    for (at, edges) in gives_up {
        let Some(gives) = t.cell(at.0, at.1).map(|cell| given(new, t, cell, at)) else { continue };
        let Some(cell) = t.cell_mut(at.0, at.1) else { continue };
        for (i, (attrs, gone)) in edges.iter().enumerate() {
            if *gone {
                take_edge(cell, i, &gives);
            } else {
                attrs.taken_from(&gives.strokes[i]).apply_to(&mut cell.strokes[i]);
            }
        }
    }
}

/// The copies of an edit of edge `i` (top, left, bottom, right; physical) of the owner cell at
/// `(r, c)` in the cells facing it, each as its owner cell and edge. A copy has the same priority
/// and the same stroke, but for attributes at which each of the two cells has what its own styles
/// (`styles`) give, as an earlier clear leaves them. Without a priority an edge is edited when it
/// isn't what its styles give (`gave`). An edge that runs on past the cell, along others, is no
/// copy. `owners` is [`Table::owners`].
fn edge_copies(
    styles: (&[CellStyle], &TableStyle),
    t: &Table,
    owners: &[(usize, usize)],
    (r, c): (usize, usize),
    i: usize,
    gave: &CellStroke,
) -> Vec<((usize, usize), usize)> {
    let nc = t.ncols();
    let owner = |r: usize, c: usize| owners.get(r * nc + c).copied().filter(|_| c < nc);
    let Some(cell) = t.cell(r, c).filter(|_| owner(r, c) == Some((r, c))) else { return Vec::new() };
    let end = |cell: &Cell, r: usize, c: usize| (r + cell.row_span.max(1) as usize, c + cell.col_span.max(1) as usize);
    let (r1, c1) = end(cell, r, c);
    // Physical left is the logical end of a right-to-left table.
    let start = (i == 1) != (t.options.direction == crate::TextDirection::RightToLeft);
    let facing: Vec<(usize, usize)> = match i {
        0 => r.checked_sub(1).map(|r| (c..c1).filter_map(|c| owner(r, c)).collect()),
        2 => Some((c..c1).filter_map(|c| owner(r1, c)).collect()),
        _ if start => c.checked_sub(1).map(|c| (r..r1).filter_map(|r| owner(r, c)).collect()),
        _ => Some((r..r1).filter_map(|r| owner(r, c1)).collect()),
    }
    .unwrap_or_default();
    let j = (i + 2) % 4;
    let (stroke, priority) = (&cell.strokes[i], cell.stroke_priorities[i]);
    let own = at_given(stroke, gave);
    if priority == 0 && CellStrokeAttrs::from_stroke(stroke).without(&own).is_empty() {
        return Vec::new();
    }
    let mut copies: Vec<((usize, usize), usize)> = facing
        .into_iter()
        .filter(|&(or, oc)| {
            let Some(other) = t.cell(or, oc) else { return false };
            let (or1, oc1) = end(other, or, oc);
            let along = if i.is_multiple_of(2) { oc >= c && oc1 <= c1 } else { or >= r && or1 <= r1 };
            if !along || priority != other.stroke_priorities[j] {
                return false;
            }
            let differ = CellStrokeAttrs::from_stroke(stroke).differing_from(&other.strokes[j]);
            let theirs = || at_given(&other.strokes[j], &given(styles, t, other, (or, oc)).strokes[j]);
            differ.is_empty() || (differ.without(&own).is_empty() && differ.without(&theirs()).is_empty())
        })
        .map(|at| (at, j))
        .collect();
    copies.dedup();
    copies
}

/// Marks a cell's `style` carries while [`Styles::keep_region_styles`] runs an edit: the prefix,
/// then the index of the cell's entry in [`RegionMarks::marks`].
const REGION_MARK: &str = "\u{0}region:";

/// What the cells marked for [`Styles::keep_region_styles`] had before the edit.
struct RegionMarks {
    /// The distinct lists of region style names the marked cells of the edited table had.
    regions: Vec<Vec<String>>,
    marks: Vec<Mark>,
}

/// One mark: the `style` the marked cells had, the index of their region styles in
/// [`RegionMarks::regions`] (`None` for cells copied from elsewhere, whose regions are never the
/// same) and their chain.
struct Mark {
    style: String,
    regions: Option<usize>,
    old: CellChain,
}

/// The region style names of the cell at `r`, `c` of `t` under `ts`, as an index into `regions`.
/// They depend only on the row's kind and the column, so each pair is looked up once (`seen`,
/// three slots per column).
pub(super) fn regions_at(
    seen: &mut [Option<usize>],
    regions: &mut Vec<Vec<String>>,
    ts: &TableStyle,
    t: &Table,
    r: usize,
    c: usize,
) -> Option<usize> {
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

/// The index of the mark in `marks` of a cell whose `style` holds one.
fn mark_of(cell: &Cell) -> Option<usize> {
    cell.style.strip_prefix(REGION_MARK)?.parse().ok()
}

/// Gives the marked cells of `t` back the style they had when marked.
fn unmark(t: &mut Table, marks: &RegionMarks) {
    for cell in &mut t.cells {
        if let Some(mark) = mark_of(cell).and_then(|k| marks.marks.get(k)) {
            cell.style.clone_from(&mark.style);
        }
    }
}

impl CellChain {
    /// Whether `cell`'s style is this chain's, as [`Self::set_style_of`] sets it.
    pub fn is_style_of(&self, cell: &Cell) -> bool {
        (cell.style.as_str(), cell.style_direct) == (self.direct.as_deref().or(self.region()).unwrap_or_default(), self.direct.is_some())
    }

    /// Sets `cell`'s style to this chain's: its direct style, else its winning region style (""
    /// when none). True when the cell changed.
    pub fn set_style_of(&self, cell: &mut Cell) -> bool {
        let before = (cell.style.clone(), cell.style_direct);
        cell.set_style(self.direct.as_deref().or(self.region()).unwrap_or_default(), self.direct.is_some());
        (cell.style.as_str(), cell.style_direct) != (before.0.as_str(), before.1)
    }
}

impl Styles {
    /// Runs `edit`, a change of `t`'s rows, columns or options, and keeps every linked cell on the
    /// region styles of the position it ends at. A cell without a direct style takes the winning
    /// region style there; a direct style ([`Cell::style_direct`]) stays above the new regions.
    /// Either way the cell's values move to its new chain, its own values staying as overrides
    /// ([`restyle_cell`] with keep). Unlinked cells stay as they are; a cell the edit copies
    /// follows like the cell it copies. `edit` must not read or set cell styles: they hold marks
    /// while it runs.
    pub fn keep_region_styles<T>(&self, t: &mut Table, edit: impl FnOnce(&mut Table) -> T) -> T {
        let marks = self.mark_region_cells(t, None);
        let out = edit(t);
        if let Some(marks) = marks {
            self.settle_region_cells(t, &marks);
        }
        out
    }

    /// [`Self::keep_region_styles`] for an `edit` that inserts cells of `copies`, cells copied
    /// from another place. `chains` holds, in the order of `copies.cells`, each copied cell's
    /// chain where it was copied from ([`Styles::copied_chains`]). A linked copied cell lands on
    /// the region styles of where it ends as a moved cell does: its direct style stays, and
    /// without one it takes the winning region style there. `copies` is as it was afterwards.
    pub fn keep_region_styles_inserting<T>(
        &self,
        t: &mut Table,
        copies: &mut Table,
        chains: &[CellChain],
        edit: impl FnOnce(&mut Table, &Table) -> T,
    ) -> T {
        let marks = self.mark_region_cells(t, Some((copies, chains)));
        let out = edit(t, copies);
        if let Some(marks) = marks {
            self.settle_region_cells(t, &marks);
            unmark(copies, &marks);
        }
        out
    }

    /// The region style names, in the order of [`TableStyle::region_styles`], of each cell of
    /// `range` in `t`, row by row: what the cells copied from there had.
    pub fn region_names(&self, t: &Table, range: CellRange) -> Vec<Vec<String>> {
        let ts = self.table_style_of(t);
        (range.r0..=range.r1).flat_map(|r| (range.c0..=range.c1).map(move |c| (r, c))).map(|(r, c)| ts.region_styles(t, r, c)).collect()
    }

    /// The chains of copied cells `cells` in this catalog, the document they were copied from,
    /// each under its region style names `regions` ([`Self::region_names`]) and its direct style.
    pub fn copied_chains(&self, regions: &[Vec<String>], cells: &[Cell]) -> Vec<CellChain> {
        regions.iter().zip(cells).map(|(names, cell)| CellChain::of_names(&self.cell, names, cell.direct_style())).collect()
    }

    /// Sets the `style` of every linked cell of `t`, and of `copies` with their `chains`, to a
    /// mark. `None` when no cell can change its region styles (the table style gives none and
    /// nothing is copied in) or a cell already holds a mark.
    fn mark_region_cells(&self, t: &mut Table, copies: Option<(&mut Table, &[CellChain])>) -> Option<RegionMarks> {
        let ts = self.table_style_of(t);
        let any_region = [&ts.body, &ts.header, &ts.footer, &ts.left_column, &ts.right_column]
            .into_iter()
            .any(|r| r.as_deref().is_some_and(|n| n != NO_CELL_STYLE));
        let marked = |t: &Table| t.cells.iter().any(|c| c.style.starts_with(REGION_MARK));
        if !(any_region || copies.is_some()) || marked(t) || copies.as_ref().is_some_and(|(copies, _)| marked(copies)) {
            return None;
        }
        let mut seen = vec![None; 3 * t.ncols()];
        let mut marks = RegionMarks { regions: Vec::new(), marks: Vec::new() };
        for (r, c) in t.positions() {
            let Some(i) = regions_at(&mut seen, &mut marks.regions, &ts, t, r, c) else { continue };
            let Some(cell) = t.cell_mut(r, c).filter(|cell| !cell.unlinked) else { continue };
            let k = match marks
                .marks
                .iter()
                .position(|m| m.regions == Some(i) && m.style == cell.style && m.old.direct.as_deref() == cell.direct_style())
            {
                Some(k) => k,
                None => {
                    let old = CellChain::of_names(&self.cell, &marks.regions[i], cell.direct_style());
                    marks.marks.push(Mark { style: cell.style.clone(), regions: Some(i), old });
                    marks.marks.len() - 1
                }
            };
            cell.style = format!("{REGION_MARK}{k}");
        }
        if let Some((copies, chains)) = copies {
            for (cell, old) in copies.cells.iter_mut().zip(chains).filter(|(cell, _)| !cell.unlinked) {
                marks.marks.push(Mark { style: cell.style.clone(), regions: None, old: old.clone() });
                cell.style = format!("{REGION_MARK}{}", marks.marks.len() - 1);
            }
        }
        Some(marks)
    }

    /// Gives each marked cell of `t` its style back. A cell whose region styles changed moves to
    /// the new ones: without a direct style it takes the winning region style there ("" when
    /// none).
    fn settle_region_cells(&self, t: &mut Table, marks: &RegionMarks) {
        let ts = self.table_style_of(t);
        let mut seen = vec![None; 3 * t.ncols()];
        let mut regions = Vec::new();
        // The new chain per (mark, new region list).
        let mut chains: Vec<(usize, usize, CellChain)> = Vec::new();
        for (r, c) in t.positions() {
            let Some(k) = t.cell(r, c).and_then(mark_of) else { continue };
            let Some(mark) = marks.marks.get(k) else { continue };
            let j = regions_at(&mut seen, &mut regions, &ts, t, r, c);
            let Some(cell) = t.cell_mut(r, c) else { continue };
            let Some(j) = j.filter(|&j| mark.regions.is_none_or(|i| regions[j] != marks.regions[i])) else {
                cell.style.clone_from(&mark.style);
                continue;
            };
            let at = chains.iter().position(|(m, n, _)| (*m, *n) == (k, j)).unwrap_or_else(|| {
                chains.push((k, j, CellChain::of_names(&self.cell, &regions[j], mark.old.direct.as_deref())));
                chains.len() - 1
            });
            let new = &chains[at].2;
            restyle_cell(cell, &mark.old, new, true);
            new.set_style_of(cell);
        }
    }

    /// Infers, for each linked cell of `t` whose style does not say how it got it, whether it is
    /// direct: a file written before [`Cell::style_direct`] holds the winning region style's name
    /// (or none) in cells that got their style from a region, and any other name in cells a style
    /// was applied to. A cell whose flag is set keeps it.
    pub fn infer_direct_styles(&self, t: &mut Table) {
        let ts = self.table_style_of(t);
        for (r, c) in t.positions() {
            let names = ts.region_styles(t, r, c);
            if let Some(cell) = t.cell_mut(r, c).filter(|cell| !cell.unlinked && !cell.style_direct) {
                cell.style_direct = inferred_direct(&self.cell, &names, &cell.style);
            }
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
        let names = ts.region_styles(&t, 0, 0);
        assert!(!inferred_direct(&[], &names, "Pending"), "an old file's region name is no direct style");
        assert!(CellChain::build(&[], &ts, &t, 0, 0, None, false).styles.is_empty());
        let shaded = CellStyle { name: "Shaded".into(), ..Default::default() };
        assert!(inferred_direct(&[shaded], &names, "Shaded"), "a style in the catalog stays direct");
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
