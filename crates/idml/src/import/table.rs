use super::values::tint;
use super::{CellRange, El, Importer, RowHeightMode, StoryId, Table, names, swatch};

/// Cells every table in one import may hold between them. A `Cell` carries a whole story, so
/// it is 1,360 bytes: 400,000 of them is about 520 MB, which is the 512 MiB the package reader
/// already allows one part of the file to decompress to, and the same count the spreadsheet
/// importer collects at most.
const MAX_IMPORT_TABLE_CELLS: usize = 400_000;

/// Clamp warnings one import writes before it says the rest were the same.
const MAX_TABLE_WARNINGS: usize = 20;

/// How large a table of `rows` x `cols` may be read when `reserved` cells have already been
/// taken, and whether the file-wide budget is what cut it down -- or `None` when the budget is
/// spent and the table is not read at all.
///
/// The per-table cap leaves a file free to hold many capped tables, so each is also clamped
/// against what is left. While there is budget, one row and one column are always kept: the table
/// is then still in the document, still says where its text went, and a file pays one cell for a
/// table it really does contain.
///
/// Past that there is nothing left to pay with. Keeping a 1 x 1 table for every further `<Table>`
/// was unbounded in the one direction the budget was meant to close: `<Table></Table>` is fifteen
/// bytes, so the 512 MiB a part may decompress to holds some 36 million of them, and a `Cell`
/// each is tens of gigabytes with every table inside both caps (noted in review).
fn budgeted_size(rows: usize, cols: usize, reserved: usize) -> Option<(usize, usize, bool)> {
    let (mut nr, mut nc) = designcraft_doc::table::clamped_size(rows, cols);
    let left = MAX_IMPORT_TABLE_CELLS.checked_sub(reserved).filter(|left| *left > 0)?;
    let over_budget = nr.saturating_mul(nc) > left;
    if over_budget {
        nc = nc.min(left);
        nr = nr.min((left / nc).max(1));
    }
    Some((nr, nc, over_budget))
}

/// Preserve the legacy uniform field only when all four sides explicitly specify every
/// property. Partial records must stay sparse so they can inherit from a parent style.
pub(super) fn uniform_cell_stroke(edges: &[designcraft_doc::CellStrokeAttrs; 4]) -> Option<designcraft_doc::CellStroke> {
    let first = edges.first()?;
    if edges.iter().any(|edge| edge != first) {
        return None;
    }
    let mut stroke = designcraft_doc::CellStroke {
        weight: first.weight?,
        color: first.color.clone()?,
        tint: first.tint?,
        kind: first.kind.clone()?,
        ..Default::default()
    };
    first.apply_to(&mut stroke);
    Some(stroke)
}

/// A `<Table>` count attribute, saturated to `0..=max`.
fn count_attr(values: &craft_idml::model::Values, key: &str, max: usize) -> usize {
    count_in(values.get(key), max)
}

fn count_in(v: Option<&str>, max: usize) -> usize {
    v.and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).map_or(0, |v| v.clamp(0.0, max as f64) as usize)
}

/// The number of caption paragraphs a `<Table>` gives (`CaptionParagraphCount`), which the story
/// marks beside the table's anchor paragraph. The story's paragraphs bound it, not the count
/// `table.options` makes: editing a caption's text can make it longer than that.
pub(super) fn caption_paragraph_count(e: &El) -> usize {
    count_in(e.get("CaptionParagraphCount"), usize::MAX)
}

fn break_in(v: Option<&str>) -> designcraft_doc::Break {
    match v.map(str::trim) {
        Some("OncePerTextFrame") => designcraft_doc::Break::OncePerFrame,
        Some("OncePerPage") => designcraft_doc::Break::OncePerPage,
        _ => designcraft_doc::Break::EveryColumn,
    }
}

/// Repeat modes, skips, stroke order, header columns and caption position of a `<Table>`, which
/// craft-idml's `table_options` does not read. `ncols` is the
/// table's column count as read, which bounds the header columns. Kept out of line: `table` recurses
/// through nested cells, and the hostile-input sweep imports them on a small stack.
#[inline(never)]
fn read_table_layout_options(values: &craft_idml::model::Values, o: &mut designcraft_doc::TableOptions, ncols: usize) {
    use designcraft_doc::{CaptionPosition, HeaderSide, StrokeOrder};
    o.header_break = break_in(values.get("BreakHeaders"));
    o.footer_break = break_in(values.get("BreakFooters"));
    o.skip_first_header = super::xsd_true(values.get("SkipFirstHeader"));
    o.skip_last_footer = super::xsd_true(values.get("SkipLastFooter"));
    // A table the file gives no order draws with the reference's default, Best Joins.
    o.stroke_order = match values.get("StrokeOrder").map(str::trim) {
        Some("RowOnTop") => StrokeOrder::RowsInFront,
        Some("ColumnOnTop") => StrokeOrder::ColumnsInFront,
        Some("InDesign2Compatibility") => StrokeOrder::Legacy,
        _ => StrokeOrder::BestJoins,
    };
    o.header_cols = count_attr(values, "NumHeaderColumns", ncols.saturating_sub(1)) as u32;
    o.header_cols_side = if values.get("HeaderColumnsPosition").is_some_and(|v| v.to_ascii_lowercase().contains("right")) {
        HeaderSide::Right
    } else {
        HeaderSide::Left
    };
    o.caption_position =
        if values.get("CaptionPosition").map(str::trim) == Some("BeforeTable") { CaptionPosition::Before } else { CaptionPosition::After };
}

impl<'r> Importer<'r> {
    /// `<Table>`: rows, columns and cells (cell `Name` is `column:row`).
    pub(super) fn table(&mut self, e: &El) -> Option<Table> {
        let model_table = craft_idml::model::Table::from_el(&crate::xml::to_craft(e));
        let table_options = model_table.values.table_options();
        let layout = craft_idml::model::TableLayout::from_table(&model_table);
        // A file's row and column counts are its claim, and a table of them is allocated whole: a
        // story holding one `<Table>` with 5,000 of each asked for 25M cells, around 34 GB, which
        // aborts the process instead of failing (#1583). What is read is clamped, and the rest of
        // this function walks the clamped slices -- indexing `t.rows`/`t.columns` by the file's
        // own counts would be out of bounds.
        //
        // Reserved before `Table::new`, so a cell's own story cannot spend the budget this table
        // is counting on.
        let Some((nr, nc, over_budget)) = budgeted_size(layout.rows.len().max(1), layout.columns.len().max(1), self.table_cells) else {
            // Said once: the file that reaches this is the one with millions of tables in it.
            if !self.table_budget_spent {
                self.table_budget_spent = true;
                self.warnings.push(format!(
                    "the tables in this file claim more than {MAX_IMPORT_TABLE_CELLS} cells between them: the rest of them were not read"
                ));
            }
            return None;
        };
        self.table_cells = self.table_cells.saturating_add(nr.saturating_mul(nc));
        if nr < layout.rows.len() || nc < layout.columns.len() {
            let why = if over_budget { "more than the tables in one file can hold between them" } else { "more than a table can hold" };
            self.table_warnings += 1;
            match self.table_warnings.cmp(&MAX_TABLE_WARNINGS) {
                std::cmp::Ordering::Less => self.warnings.push(format!(
                    "a table of {} rows and {} columns was read as {nr} x {nc}: {why}",
                    layout.rows.len(),
                    layout.columns.len()
                )),
                std::cmp::Ordering::Equal => {
                    self.warnings.push(format!("more than {MAX_TABLE_WARNINGS} tables were read smaller than this file claims"))
                }
                std::cmp::Ordering::Greater => {}
            }
        }
        let id = self.alloc();
        // XML elements name the table and its cells by their Self (`XMLContent`).
        if let Some(me) = model_table.values.self_id() {
            self.xml.tables.insert(me.to_string(), id);
        }
        let rows = &layout.rows[..nr.min(layout.rows.len())];
        let cols = &layout.columns[..nc.min(layout.columns.len())];
        let mut t = Table::new(id, nr, nc, 0, 0, 0.0);
        t.options.direction = if table_options.direction.as_deref() == Some("RightToLeftDirection") {
            designcraft_doc::TextDirection::RightToLeft
        } else {
            designcraft_doc::TextDirection::LeftToRight
        };
        for (row, re) in t.rows.iter_mut().zip(rows) {
            read_row(row, re);
        }
        for (c, ce) in cols.iter().enumerate() {
            t.columns[c].width = ce.single_column_width().unwrap_or(72.0).max(3.0);
        }
        let h = table_options.header_rows.unwrap_or(0.0) as usize;
        let f = table_options.footer_rows.unwrap_or(0.0) as usize;
        if h.saturating_add(f) < nr {
            t.set_header_footer(h, f);
        }
        let style_name =
            table_options.applied_style.as_deref().map(|r| self.table_style_ref(r)).unwrap_or_else(|| designcraft_doc::BASIC_TABLE.into());
        let style = self.styles.resolve_table_style(&style_name);
        style.apply_to(&mut t, &self.styles.cell);
        // IDML distinguishes an explicit AppliedCellStyle from the effective region style.
        for cell in &mut t.cells {
            cell.style.clear();
        }
        // Table-local options override the named table style. Cell styles are already
        // materialized independently, so their edges retain their higher precedence.
        let mut border_unset = style.border.is_none() && style.borders.iter().all(|b| b.is_empty());
        let mut borders = std::array::from_fn::<_, 4, _>(|i| t.options.border_for(i).clone());
        for ((attrs, border), side) in table_options.borders.into_iter().zip(&mut borders).zip(["Top", "Left", "Bottom", "Right"]) {
            let mut attrs = self.map_stroke_values(attrs);
            attrs.overprint = model_table.values.boolean(&format!("{side}BorderStrokeOverprint"));
            attrs.gap_overprint = model_table.values.boolean(&format!("{side}BorderStrokeGapOverprint"));
            border_unset &= attrs.is_empty();
            attrs.apply_to(border);
        }
        t.options.border = borders[0].clone();
        t.options.borders = borders.map(Some);
        t.options.space_before = table_options.space_before.unwrap_or(t.options.space_before);
        t.options.space_after = table_options.space_after.unwrap_or(t.options.space_after);
        t.options.repeat_header = table_options.repeat_header;
        t.options.repeat_footer = table_options.repeat_footer;
        read_table_layout_options(&model_table.values, &mut t.options, nc);
        // A local count may enable a pattern disabled by its parent style. Merge before
        // materialization so the parent's colors/tints are still available in that case.
        let mut row_fills = style.row_fills.clone();
        row_fills.merge(&self.alt_fill_attrs(e, "Row"));
        row_fills.apply_to(&mut t.options.alt_rows);
        let mut column_fills = style.column_fills.clone();
        column_fills.merge(&self.alt_fill_attrs(e, "Column"));
        column_fills.apply_to(&mut t.options.alt_cols);
        let mut row_strokes = style.row_strokes.clone();
        row_strokes.merge(&self.alt_stroke_attrs(e, "Row"));
        row_strokes.apply_to(&mut t.options.row_strokes);
        let mut column_strokes = style.column_strokes.clone();
        column_strokes.merge(&self.alt_stroke_attrs(e, "Column"));
        column_strokes.apply_to(&mut t.options.column_strokes);
        let mut regions = Vec::new();
        for model_cell in model_table.cells() {
            let options = model_cell.options();
            let Some((c, r)) = model_cell.position().map(|(c, r)| (c as usize, r as usize)) else {
                continue;
            };
            if r >= nr || c >= nc {
                continue;
            }
            // Preserve the prior importer behavior for malformed positive spans such as `inf`:
            // saturate the float-to-integer conversion, then clamp before grid arithmetic.
            let span = |key| model_cell.values.prop(key).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(1.0).max(1.0) as usize;
            let rs = span("RowSpan").min(nr - r);
            let cs = span("ColumnSpan").min(nc - c);
            // The cell stays boxed while its story is read: that read recurses through nested tables, and a
            // `Cell` held in this frame would be paid for at every level.
            let mut cell = self.styled_cell(&t, r, c, &model_cell.values);
            let cell_el = crate::xml::from_craft(model_cell.to_el());
            if let Some(me) = model_cell.values.self_id() {
                self.xml.cells.insert(me.to_string(), (id, r * nc + c));
            }
            let default_para = cell.text.paras.first().cloned().unwrap_or_default();
            cell.text = self.story_with_para(StoryId(0), &cell_el, default_para);
            self.read_cell_attrs(&mut cell, &options, &model_cell.values, border_unset);
            if let Some(slot) = t.cell_mut(r, c) {
                // A swap moves the cell in without a `Cell`-sized temporary in this frame.
                std::mem::swap(slot, &mut *cell);
            }
            if rs > 1 || cs > 1 {
                regions.push(CellRange { r0: r, c0: c, r1: (r + rs - 1).min(nr - 1), c1: (c + cs - 1).min(nc - 1) });
            }
        }
        for rg in regions {
            let _ = t.merge(rg);
        }
        Some(t)
    }

    /// The cell at `r`, `c` of `t` with the cell style the file applies to it.
    #[inline(never)]
    fn styled_cell(&self, t: &Table, r: usize, c: usize, values: &craft_idml::model::Values) -> Box<designcraft_doc::Cell> {
        let mut cell = Box::new(t.cell(r, c).cloned().unwrap_or_default());
        let cell_style = values.get("AppliedCellStyle").map(|r| self.cell_style_ref(r)).unwrap_or_else(|| designcraft_doc::NO_CELL_STYLE.into());
        if cell_style != designcraft_doc::NO_CELL_STYLE {
            designcraft_doc::resolve_cell_style(&self.styles.cell, &cell_style).apply_to(&mut cell);
        }
        // A style the file applies to the cell is direct, even when its region gives the same one.
        cell.set_style(&cell_style, true);
        cell
    }

    /// A cell's local fill, insets, alignment, rotation, clipping and edge strokes.
    fn read_cell_attrs(
        &mut self,
        cell: &mut designcraft_doc::Cell,
        options: &craft_idml::model::CellOptions,
        values: &craft_idml::model::Values,
        border_unset: bool,
    ) {
        if let Some(fc) = options.fill_color.as_deref() {
            cell.fill = self.swatch_ref(fc);
        }
        if let Some(tint) = tint(options.fill_tint) {
            cell.fill_tint = tint;
        }
        if let Some(on) = values.boolean("OverprintFill") {
            cell.fill_overprint = on;
        }
        if let Some(a) = values.num("GradientFillAngle").filter(|a| a.is_finite() && *a != 0.0) {
            cell.gradient_angle = Some(a);
        }
        for (i, inset) in options.insets.iter().enumerate() {
            if let Some(v) = inset {
                cell.insets[i] = v.max(0.0);
            }
        }
        // Any graphic inset given that differs from the text insets makes the cell's graphic insets its own; a side
        // left out keeps its current value. Export writes the text insets for a cell without its own, so equal ones
        // keep the graphic box following the text insets.
        let graphic = ["GraphicTopInset", "GraphicLeftInset", "GraphicBottomInset", "GraphicRightInset"].map(|key| values.num(key));
        if graphic.iter().any(Option::is_some) {
            let mut insets = cell.graphic_box_insets();
            for (slot, v) in insets.iter_mut().zip(graphic) {
                if let Some(v) = v {
                    *slot = v.clamp(0.0, 8640.0);
                }
            }
            cell.graphic_insets = (insets != cell.insets).then_some(insets);
        }
        // `ClipContentToCell` is the older name of the text cell's switch.
        if let Some(on) = values.boolean("ClipContentToTextCell").or_else(|| values.boolean("ClipContentToCell")) {
            cell.clip_text = on;
        }
        if let Some(on) = values.boolean("ClipContentToGraphicCell") {
            cell.clip_graphic = on;
        }
        if let Some(v) = values.num("ParagraphSpacingLimit") {
            cell.paragraph_spacing_limit = v.clamp(0.0, 8640.0);
        }
        if let Some(vj) = options.vertical_justification.as_deref() {
            cell.vj = names::vj_in(vj);
        }
        if let Some(fb) = options.first_baseline_offset.as_deref() {
            cell.first_baseline = names::first_baseline_in(fb);
        }
        if let Some(min) = options.minimum_first_baseline_offset {
            cell.first_baseline_min = min.clamp(0.0, 8640.0);
        }
        let rotation = options.rotation_angle.unwrap_or(cell.rotation);
        let (quarter, snapped) = quarter_turn(rotation);
        cell.rotation = quarter;
        if snapped {
            self.off_quarter_rotations += 1;
        }
        self.read_cell_diagonal(&mut cell.diagonal, values);
        for (i, (stroke, side)) in options.edge_strokes.iter().cloned().zip(["TopEdge", "LeftEdge", "BottomEdge", "RightEdge"]).enumerate() {
            let mut attrs = self.map_stroke_values(stroke);
            attrs.overprint = values.boolean(&format!("{side}StrokeOverprint"));
            attrs.gap_overprint = values.boolean(&format!("{side}StrokeGapOverprint"));
            attrs.apply_to(&mut cell.strokes[i]);
            cell.stroke_defined[i] |= !attrs.is_empty();
            let priority = options.edge_stroke_priorities[i];
            cell.stroke_priorities[i] = priority;
            // Preserve style-defined edges and #102's positive-priority local overrides.
            cell.border_overrides[i] |= priority > 0;
            // No table or table style border is given anywhere, so the built-in 1 pt default must not
            // draw over an outer edge the cell explicitly hides (weight 0 or the None swatch), as InDesign draws nothing.
            let hidden = attrs.weight == Some(0.0) || attrs.color.as_deref() == Some(swatch::NONE);
            cell.border_overrides[i] |= border_unset && hidden;
        }
    }
}

impl Importer<'_> {
    /// A cell's diagonal lines (`TopLeftDiagonalLine`, `TopRightDiagonalLine`), their stroke (`DiagonalLineStroke…`,
    /// as an edge's) and `DiagonalLineInFront`. An attribute left out keeps the cell style's value.
    fn read_cell_diagonal(&mut self, d: &mut designcraft_doc::CellDiagonal, values: &craft_idml::model::Values) {
        use designcraft_doc::DiagonalLines::{Crossed, None as No, TopLeft, TopRight};
        let (down, up) = (values.boolean("TopLeftDiagonalLine"), values.boolean("TopRightDiagonalLine"));
        if down.is_some() || up.is_some() {
            let down = down.unwrap_or(matches!(d.lines, TopLeft | Crossed));
            let up = up.unwrap_or(matches!(d.lines, TopRight | Crossed));
            d.lines = match (down, up) {
                (true, true) => Crossed,
                (true, false) => TopLeft,
                (false, true) => TopRight,
                (false, false) => No,
            };
        }
        if let Some(front) = values.boolean("DiagonalLineInFront") {
            d.in_front = front;
        }
        let text = |key: &str| values.prop(key).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let attrs = designcraft_doc::CellStrokeAttrs {
            weight: values.num("DiagonalLineStrokeWeight").filter(|w| w.is_finite()).map(|w| w.clamp(0.0, 1000.0)),
            color: text("DiagonalLineStrokeColor").map(|v| self.swatch_ref(&v)),
            tint: tint(values.num("DiagonalLineStrokeTint")),
            kind: text("DiagonalLineStrokeType").map(|v| names::stroke_type_in(&v)),
            gap_color: text("DiagonalLineStrokeGapColor").map(|v| self.swatch_ref(&v)),
            gap_tint: tint(values.num("DiagonalLineStrokeGapTint")),
            overprint: values.boolean("DiagonalLineStrokeOverprint"),
            gap_overprint: values.boolean("DiagonalLineStrokeGapOverprint"),
        };
        attrs.apply_to(&mut d.stroke);
    }
}

/// A row's height and kind, Keep Options and Maximum. Kept out of the table reader, which recurses through its
/// cells' stories, so its stack frame stays small.
#[inline(never)]
fn read_row(row: &mut designcraft_doc::Row, re: &craft_idml::model::TableRow) {
    let auto = re.auto_grow().unwrap_or(true);
    row.mode = if auto { RowHeightMode::AtLeast } else { RowHeightMode::Exactly };
    row.height = if auto { re.minimum_height().unwrap_or(3.0) } else { re.single_row_height().unwrap_or(12.0) };
    // Keep Options: unknown values (including the "StartAnywhere" spelling) read as Anywhere.
    row.start = re.values.prop("StartRow").and_then(|v| names::start_para_in(v.trim())).unwrap_or_default();
    row.keep_with_next = re.values.boolean("KeepWithNextRow").unwrap_or(false);
    row.max_height = re.values.num("MaximumHeight").map_or(designcraft_doc::DEFAULT_MAX_ROW_HEIGHT, |v| v.clamp(0.0, 10_000.0));
}

/// `degrees` as 0, 90, 180 or 270, and whether it had to be moved to get there (it was not a whole quarter turn).
fn quarter_turn(degrees: f64) -> (f64, bool) {
    if !degrees.is_finite() {
        return (0.0, true);
    }
    let turns = (degrees / 90.0).round();
    let snapped = (degrees - turns * 90.0).abs() > 1e-6;
    (turns.rem_euclid(4.0) * 90.0 + 0.0, snapped)
}

#[cfg(test)]
mod budget_tests {
    use super::{MAX_IMPORT_TABLE_CELLS, budgeted_size};

    /// One table is capped, but a file chooses how many tables it has: three tables each at the
    /// per-table cap asked for 750,000 cells, about 1 GB of `Cell`, with every table inside its
    /// own limit (noted in review of #1583).
    #[test]
    fn the_tables_in_one_file_are_capped_between_them() {
        let mut reserved = 0;
        let mut sizes = Vec::new();
        for _ in 0..4 {
            let size = budgeted_size(500, 1000, reserved);
            if let Some((nr, nc, _)) = size {
                reserved += nr * nc;
            }
            sizes.push(size);
        }
        assert_eq!(sizes[0], Some((250, 1000, false)), "the first table is held by the per-table cap alone");
        assert_eq!(sizes[1], Some((150, 1000, true)), "the second gets what is left of the file's budget");
        assert_eq!(sizes[2], None, "and the third is not read: there is nothing left to pay for it");
        assert_eq!(sizes[3], None, "nor any after it");
        assert_eq!(reserved, MAX_IMPORT_TABLE_CELLS, "the budget is spent exactly, not overspent");
    }

    /// The budget is a hard limit, not a floor: keeping one cell for every further table was
    /// unbounded in the one direction the budget exists to close, since a `<Table></Table>` is
    /// fifteen bytes and a part may decompress to 512 MiB (noted in review).
    #[test]
    fn a_spent_budget_stops_reading_tables_altogether() {
        let claims = [(0, 0), (1, 1), (7, 3), (usize::MAX, usize::MAX), (1, usize::MAX), (usize::MAX, 1), (10_000, 1_000), (2, 0)];
        let mut reserved = 0usize;
        let mut read = 0usize;
        let mut skipped = 0usize;
        // Every claim, several times over, in an order that exhausts the budget part way through.
        for _ in 0..4 {
            for (rows, cols) in claims {
                match budgeted_size(rows.max(1), cols.max(1), reserved) {
                    Some((nr, nc, _)) => {
                        assert!(nr >= 1 && nc >= 1, "{rows} x {cols} was read as {nr} x {nc}: a table has nowhere to put its text");
                        reserved += nr * nc;
                        read += 1;
                    }
                    None => skipped += 1,
                }
                assert!(reserved <= MAX_IMPORT_TABLE_CELLS, "{read} tables reserved {reserved} cells, past the budget");
            }
        }
        assert_eq!(reserved, MAX_IMPORT_TABLE_CELLS, "this sequence does reach the budget");
        assert!(skipped > 0, "and does go on asking after it: {skipped} tables were not read");
    }

    /// Below the budget nothing is clamped by it, so an ordinary file is read exactly as before.
    #[test]
    fn an_ordinary_file_is_not_touched_by_the_budget() {
        for (rows, cols) in [(1, 1), (2, 3), (50, 20), (250, 1000)] {
            assert_eq!(budgeted_size(rows, cols, 0), Some((rows, cols, false)), "{rows} x {cols}");
        }
    }
}
