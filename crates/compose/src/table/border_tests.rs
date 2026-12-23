use super::*;
use designcraft_doc::{CellRange, ParaFormat, SpreadRef, build::NewDocument};

fn compose_table(table: Table) -> ComposedStory {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, 200.0), layer, "", ParaFormat::default()).unwrap();
    doc.story_mut(sid).unwrap().insert_table(0, table);
    crate::compose_story(&doc, sid, &ComposeOptions::default())
}

#[test]
fn explicit_cell_edges_override_table_border_without_changing_native_defaults() {
    let mut table = Table::new(77, 1, 1, 0, 0, 100.0);
    table.options.border.weight = 2.0;
    table.cell_mut(0, 0).unwrap().strokes = std::array::from_fn(|_| CellStroke::none());
    let native = compose_table(table.clone());
    let strokes = &native.frames[0].tables[0].strokes;
    assert_eq!(strokes.len(), 4, "default cells still use all four table borders");
    assert!(strokes.iter().all(|s| s.stroke.weight == 2.0));

    let cell = table.cell_mut(0, 0).unwrap();
    cell.border_overrides = [true, true, true, false];
    cell.strokes[2] = CellStroke { weight: 3.0, ..Default::default() };
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2, "top and left None overrides suppress borders");
    let bottom = fragment.strokes.iter().find(|s| s.a.y == fragment.rect.y1 && s.b.y == fragment.rect.y1).unwrap();
    assert_eq!(bottom.stroke.weight, 3.0);
    let right = fragment.strokes.iter().find(|s| s.a.x == fragment.rect.x1 && s.b.x == fragment.rect.x1).unwrap();
    assert_eq!(right.stroke.weight, 2.0, "unoverridden right edge keeps the table border");
}

#[test]
fn diagonal_lines_cross_the_placed_cell_corner_to_corner() {
    let mut table = Table::new(77, 2, 2, 0, 0, 100.0);
    let stroke = CellStroke { weight: 3.0, ..Default::default() };
    let cell = table.cell_mut(0, 0).unwrap();
    cell.col_span = 2;
    cell.diagonal = designcraft_doc::CellDiagonal { lines: designcraft_doc::DiagonalLines::Crossed, stroke: stroke.clone(), in_front: false };
    table.cell_mut(1, 0).unwrap().diagonal.lines = designcraft_doc::DiagonalLines::TopLeft;
    table.cell_mut(1, 0).unwrap().diagonal.stroke.color = designcraft_color::swatch::NONE.into();
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    let merged = fragment.cells.iter().find(|c| (c.row, c.col) == (0, 0)).unwrap();
    let r = merged.rect;
    let ends: Vec<_> = merged.diagonals.iter().map(|s| (s.a, s.b)).collect();
    assert_eq!(ends, [(Point::new(r.x0, r.y0), Point::new(r.x1, r.y1)), (Point::new(r.x1, r.y0), Point::new(r.x0, r.y1))], "across the merged cell");
    assert!(merged.diagonals.iter().all(|s| s.stroke == stroke) && !merged.diagonals_in_front);
    assert!(fragment.cells.iter().filter(|c| c.row == 1).all(|c| c.diagonals.is_empty()), "none, or an invisible stroke, draws nothing");
    assert!(fragment.strokes.iter().all(|s| s.a.x == s.b.x || s.a.y == s.b.y), "the edges stay edges");
}

#[test]
fn diagonal_lines_move_with_their_cell_in_a_bottom_justified_frame() {
    let mut table = Table::new(77, 1, 1, 0, 0, 100.0);
    table.cell_mut(0, 0).unwrap().diagonal.lines = designcraft_doc::DiagonalLines::TopLeft;
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (fid, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 300.0), layer, "", ParaFormat::default()).unwrap();
    doc.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = VerticalJustification::Bottom;
    doc.story_mut(sid).unwrap().insert_table(0, table);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    let cell = &composed.frames[0].tables[0].cells[0];
    assert!(cell.rect.y0 > 100.0, "the table sits at the bottom: {:?}", cell.rect);
    let s = &cell.diagonals[0];
    assert_eq!((s.a, s.b), (Point::new(cell.rect.x0, cell.rect.y0), Point::new(cell.rect.x1, cell.rect.y1)));
}

#[test]
fn merged_cell_keeps_explicit_border_suppression() {
    let mut table = Table::new(77, 2, 2, 0, 0, 100.0);
    table.merge(CellRange::new(0, 0, 1, 1)).unwrap();
    let cell = table.cell_mut(0, 0).unwrap();
    cell.border_overrides = [true; 4];
    cell.strokes = std::array::from_fn(|_| CellStroke::none());
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.cells.len(), 1);
    assert!(fragment.strokes.is_empty());
}

fn rule_table(body: usize, cols: usize, header: usize, footer: usize) -> Table {
    let mut table = Table::new(77, body, cols, header, footer, 100.0);
    table.options.border = CellStroke::none();
    for row in &mut table.rows {
        row.height = 20.0;
        row.mode = RowHeightMode::Exactly;
    }
    for cell in &mut table.cells {
        cell.insets = [0.0; 4];
        cell.strokes = std::array::from_fn(|_| CellStroke::none());
    }
    table
}

fn set_rule(table: &mut Table, row: usize, col: usize, side: usize, weight: f64, priority: i32) {
    let cell = table.cell_mut(row, col).unwrap();
    cell.strokes[side] = CellStroke { weight, ..Default::default() };
    cell.stroke_defined[side] = true;
    cell.stroke_priorities[side] = priority;
}

fn assert_no_overlapping_rules(fragment: &TableFrag) {
    for (i, a) in fragment.strokes.iter().enumerate() {
        for b in &fragment.strokes[i + 1..] {
            let horizontal_overlap = a.a.y == a.b.y && a.a.y == b.a.y && b.a.y == b.b.y && a.a.x.max(b.a.x) < a.b.x.min(b.b.x);
            let vertical_overlap = a.a.x == a.b.x && a.a.x == b.a.x && b.a.x == b.b.x && a.a.y.max(b.a.y) < a.b.y.min(b.b.y);
            assert!(!horizontal_overlap && !vertical_overlap, "duplicate shared edge: {a:?}, {b:?}");
        }
    }
}

#[test]
fn header_bottom_only_style_survives_zero_body_edges() {
    // Synthetic equivalent of a header with a one-point bottom rule and zero on all
    // remaining header/body edges. Both sides supply style formatting at priority zero.
    let mut table = rule_table(2, 3, 1, 0);
    for cell in &mut table.cells {
        cell.stroke_defined = [true; 4];
        cell.border_overrides = [true; 4];
    }
    for col in 0..3 {
        set_rule(&mut table, 0, col, 2, 1.0, 0);
    }
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    let y = fragment.cell(0, 0).unwrap().rect.y1;
    assert_eq!(fragment.strokes.len(), 3);
    assert!(fragment.strokes.iter().all(|s| s.a.y == y && s.b.y == y && s.stroke.weight == 1.0));
    assert_eq!(fragment.strokes.iter().map(|s| s.b.x - s.a.x).sum::<f64>(), 100.0);
    assert_no_overlapping_rules(fragment);
}

#[test]
fn shared_rules_choose_numeric_priority_once_and_preserve_drawing_order() {
    let mut table = rule_table(2, 2, 0, 0);
    set_rule(&mut table, 0, 0, 2, 3.0, 7);
    set_rule(&mut table, 1, 0, 0, 1.0, 4);
    set_rule(&mut table, 0, 0, 3, 4.0, 3);
    set_rule(&mut table, 0, 1, 1, 2.0, 9);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2);
    let horizontal = &fragment.strokes[0];
    assert_eq!(horizontal.a.y, horizontal.b.y);
    assert_eq!(horizontal.stroke.weight, 3.0);
    let vertical = &fragment.strokes[1];
    assert_eq!(vertical.a.x, vertical.b.x);
    assert_eq!(vertical.stroke.weight, 2.0, "higher priority draws last at a crossing");
    assert_no_overlapping_rules(fragment);
}

#[test]
fn signed_negative_priorities_resolve_and_draw_in_numeric_order() {
    let mut table = rule_table(2, 2, 0, 0);
    set_rule(&mut table, 0, 0, 2, 1.0, -2);
    set_rule(&mut table, 1, 0, 0, 3.0, -1);
    set_rule(&mut table, 0, 0, 3, 2.0, -3);
    set_rule(&mut table, 0, 1, 1, 4.0, -2);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2);
    assert_eq!(fragment.strokes[0].stroke.weight, 4.0, "priority -2 draws before -1");
    assert_eq!(fragment.strokes[0].a.x, fragment.strokes[0].b.x);
    assert_eq!(fragment.strokes[1].stroke.weight, 3.0, "priority -1 wins over -2");
    assert_eq!(fragment.strokes[1].a.y, fragment.strokes[1].b.y);
    assert_no_overlapping_rules(fragment);
}

#[test]
fn default_zero_priority_beats_a_negative_priority_rule() {
    let mut table = rule_table(2, 1, 0, 0);
    set_rule(&mut table, 0, 0, 2, 3.0, -1);
    assert_eq!(table.cell(1, 0).unwrap().stroke_priorities, [0; 4]);
    let composed = compose_table(table.clone());
    assert!(composed.frames[0].tables[0].strokes.is_empty(), "priority zero None suppresses priority -1");
    table.cell_mut(1, 0).unwrap().strokes[0] = CellStroke::default();
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 1);
    assert_eq!(fragment.strokes[0].stroke.weight, 1.0, "the priority-zero native rule wins over priority -1");
}

#[test]
fn higher_priority_zero_or_none_suppresses_a_visible_shared_rule() {
    for invisible in [CellStroke::none(), CellStroke { color: designcraft_color::swatch::NONE.into(), ..Default::default() }] {
        let mut table = rule_table(2, 2, 0, 0);
        set_rule(&mut table, 0, 0, 2, 3.0, 7);
        set_rule(&mut table, 1, 0, 0, 0.0, 8);
        table.cell_mut(1, 0).unwrap().strokes[0] = invisible.clone();
        set_rule(&mut table, 0, 0, 3, 3.0, 7);
        set_rule(&mut table, 0, 1, 1, 0.0, 8);
        table.cell_mut(0, 1).unwrap().strokes[1] = invisible;
        let composed = compose_table(table);
        assert!(composed.frames[0].tables[0].strokes.is_empty());
    }
}

#[test]
fn supplied_zero_shared_edge_beats_missing_native_default() {
    let mut table = Table::new(77, 2, 1, 0, 0, 100.0);
    table.options.border = CellStroke::none();
    let upper = table.cell_mut(0, 0).unwrap();
    upper.strokes[2] = CellStroke::none();
    upper.stroke_defined[2] = true;
    let composed = compose_table(table.clone());
    assert!(composed.frames[0].tables[0].strokes.is_empty(), "explicit zero beats a missing edge's one-point default");
    table.cell_mut(0, 0).unwrap().stroke_defined[2] = false;
    let composed = compose_table(table);
    assert_eq!(composed.frames[0].tables[0].strokes.len(), 1, "a missing zero cannot suppress the opposite visible default");
}

/// A spacer row in IDML with `[None]` cell style and only edge priorities (no stroke of its own)
/// between a row whose style draws a thin rule and a row whose style draws none: at equal priority
/// the styled edges win, so the 1 pt default draws no lines across the table (price table, 84202).
#[test]
fn a_priority_without_a_rule_loses_an_equal_priority_tie_to_a_styled_edge() {
    let mut table = rule_table(3, 2, 0, 0);
    for col in 0..2 {
        set_rule(&mut table, 0, col, 2, 0.5, 34);
        set_rule(&mut table, 2, col, 0, 0.0, 11);
        table.cell_mut(2, col).unwrap().border_overrides[0] = true;
        let spacer = table.cell_mut(1, col).unwrap();
        spacer.strokes[0] = CellStroke::default();
        spacer.strokes[2] = CellStroke::default();
        spacer.stroke_priorities[0] = 34;
        spacer.stroke_priorities[2] = 11;
        spacer.border_overrides[0] = true;
        spacer.border_overrides[2] = true;
    }
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    let top = fragment.cell(1, 0).unwrap().rect.y0;
    assert_eq!(fragment.strokes.len(), 2, "{:?}", fragment.strokes);
    assert!(fragment.strokes.iter().all(|s| s.a.y == top && s.b.y == top && s.stroke.weight == 0.5), "{:?}", fragment.strokes);
    assert_no_overlapping_rules(fragment);
}

/// The same spacer under a cell spanning many rows, whose bottom has a lower priority than the
/// spacer's top: InDesign still shows the spanning cell's rule there (the spacer has none of its own).
#[test]
fn a_priority_without_a_rule_loses_even_at_a_higher_priority() {
    // Rows 0 and 1 merged into one cell, the spacer in row 2.
    let mut table = rule_table(3, 1, 0, 0);
    table.merge(CellRange::new(0, 0, 1, 0)).unwrap();
    set_rule(&mut table, 0, 0, 2, 0.5, 1);
    let spacer = table.cell_mut(2, 0).unwrap();
    spacer.strokes[0] = CellStroke::default();
    spacer.stroke_priorities[0] = 82;
    spacer.border_overrides[0] = true;
    let width: f64 = table.columns.iter().map(|column| column.width).sum();
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    let y = fragment.cell(2, 0).unwrap().rect.y0;
    assert_eq!(fragment.cell(0, 0).unwrap().rect.y1, y, "the merged cell spans the two rows above the spacer");
    assert_eq!(fragment.strokes.len(), 1, "{:?}", fragment.strokes);
    let rule = &fragment.strokes[0];
    assert!(rule.a.y == y && rule.b.y == y && rule.stroke.weight == 0.5, "{rule:?}");
    let merged = fragment.cell(0, 0).unwrap().rect;
    assert_eq!(merged.width(), width, "the merged cell is as wide as the table's columns");
    assert_eq!((rule.a.x, rule.b.x), (merged.x0, merged.x1), "the rule spans the merged cell");
}

#[test]
fn specified_zero_priority_outer_edges_keep_per_side_table_borders() {
    for direction in [designcraft_doc::TextDirection::LeftToRight, designcraft_doc::TextDirection::RightToLeft] {
        let mut table = rule_table(1, 1, 0, 0);
        table.options.direction = direction;
        table.options.borders = std::array::from_fn(|i| Some(CellStroke { weight: (i + 1) as f64, ..Default::default() }));
        table.cell_mut(0, 0).unwrap().stroke_defined = [true; 4];
        let composed = compose_table(table);
        let fragment = &composed.frames[0].tables[0];
        assert_eq!(fragment.strokes.len(), 4);
        for rule in &fragment.strokes {
            let expected = if rule.a.y == rule.b.y {
                if rule.a.y == fragment.rect.y0 { 1.0 } else { 3.0 }
            } else if rule.a.x == fragment.rect.x0 {
                2.0
            } else {
                4.0
            };
            assert_eq!(rule.stroke.weight, expected, "priority-zero cell values do not override perimeter formatting");
        }
        assert_no_overlapping_rules(fragment);
    }
}

fn uniform_pattern(weight: f64) -> designcraft_doc::AltStrokes {
    let stroke = CellStroke { weight, ..Default::default() };
    designcraft_doc::AltStrokes { first: 1, next: 1, first_stroke: stroke.clone(), next_stroke: stroke, skip_first: 0, skip_last: 0 }
}

#[test]
fn uniform_zero_table_patterns_suppress_missing_grid_edges_but_not_perimeter() {
    let mut table = Table::new(77, 2, 2, 0, 0, 100.0);
    table.options.row_strokes = Some(uniform_pattern(0.0));
    table.options.column_strokes = Some(uniform_pattern(0.0));
    table.options.border.weight = 2.0;
    let composed = compose_table(table.clone());
    let fragment = &composed.frames[0].tables[0];
    assert!(!fragment.strokes.is_empty(), "table perimeter remains visible");
    assert!(fragment.strokes.iter().all(|s| {
        s.stroke.weight == 2.0
            && ((s.a.x == s.b.x && (s.a.x == fragment.rect.x0 || s.a.x == fragment.rect.x1))
                || (s.a.y == s.b.y && (s.a.y == fragment.rect.y0 || s.a.y == fragment.rect.y1)))
    }));
    assert_no_overlapping_rules(fragment);
    table.options.border = CellStroke::none();
    set_rule(&mut table, 0, 0, 2, 3.0, 0);
    set_rule(&mut table, 0, 1, 1, 4.0, 0);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2, "supplied cell strokes override the table patterns");
    assert!(fragment.strokes.iter().any(|s| s.stroke.weight == 3.0));
    assert!(fragment.strokes.iter().any(|s| s.stroke.weight == 4.0));
    assert_no_overlapping_rules(fragment);
}

#[test]
fn uniform_visible_table_patterns_supply_continuous_rules_below_explicit_none() {
    let mut table = Table::new(77, 2, 2, 0, 0, 100.0);
    table.options.border = CellStroke::none();
    table.options.row_strokes = Some(uniform_pattern(2.0));
    table.options.column_strokes = Some(uniform_pattern(3.0));
    let composed = compose_table(table.clone());
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2, "a table pattern stays continuous across cell boundaries");
    assert!(fragment.strokes.iter().any(|s| s.stroke.weight == 2.0 && s.b.x - s.a.x == 100.0));
    assert!(fragment.strokes.iter().any(|s| s.stroke.weight == 3.0 && s.b.y - s.a.y == fragment.rect.height()));
    for cell in &mut table.cells {
        cell.strokes = std::array::from_fn(|_| CellStroke::none());
        cell.stroke_defined = [true; 4];
    }
    let composed = compose_table(table);
    assert!(composed.frames[0].tables[0].strokes.is_empty(), "explicit cell None is stronger than table patterns");
}

fn row_pattern(first: usize, next: usize, heavy: f64, thin: f64) -> designcraft_doc::AltStrokes {
    designcraft_doc::AltStrokes {
        first: first as u32,
        next: next as u32,
        first_stroke: CellStroke { weight: heavy, ..Default::default() },
        next_stroke: CellStroke { weight: thin, ..Default::default() },
        skip_first: 0,
        skip_last: 0,
    }
}

/// The weight of the horizontal rule at `y` that crosses the middle of `cell`.
fn rule_across(fragment: &TableFrag, y: f64, cell: Rect) -> Option<f64> {
    let mid = (cell.x0 + cell.x1) / 2.0;
    fragment.strokes.iter().find(|s| s.a.y == y && s.b.y == y && s.a.x <= mid && s.b.x >= mid).map(|s| s.stroke.weight)
}

#[test]
fn row_patterns_alternate_body_lines_and_column_patterns_reach_the_header() {
    // One header row (source row 0) and six body rows (source rows 1..=6) with native cell strokes.
    let mut table = rule_table(6, 2, 1, 0);
    for cell in &mut table.cells {
        cell.strokes = std::array::from_fn(|_| CellStroke::default());
    }
    table.options.row_strokes = Some(designcraft_doc::AltStrokes { skip_last: 1, ..row_pattern(1, 1, 3.0, 0.5) });
    let column = uniform_pattern(2.0);
    let column_weight = column.first_stroke.weight;
    table.options.column_strokes = Some(column);
    // Body row 1 (source row 2) supplies its bottom edge in column 0.
    let supplied = 5.0;
    set_rule(&mut table, 2, 0, 2, supplied, 0);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    let rect = |r: usize, c: usize| fragment.cell(r, c).unwrap().rect;
    let below = |r: usize, c: usize| rule_across(fragment, rect(r, c).y1, rect(r, c)).unwrap();
    assert!(below(1, 1) > below(2, 1), "the first run is heavier than the next");
    assert_eq!(below(3, 1), below(1, 1), "the third body line starts the pattern again");
    assert_eq!(below(0, 1), CellStroke::default().weight, "the header/body line keeps the cell stroke");
    assert_eq!(below(5, 1), CellStroke::default().weight, "Skip Last 1 frees the line above the last body row");
    assert_eq!(below(2, 0), supplied, "a cell that supplies the edge wins over the pattern");
    let header = rect(0, 0);
    let in_header = |s: &&StrokeSeg| s.a.x == header.x1 && s.b.x == header.x1 && s.a.y <= header.y0 && s.b.y >= header.y1;
    assert_eq!(fragment.strokes.iter().find(in_header).map(|s| s.stroke.weight), Some(column_weight), "the column pattern draws in the header row");
    assert_no_overlapping_rules(fragment);
}

#[test]
fn a_split_table_continues_the_alternation() {
    // Body lines 0, 1, 2 take heavy, thin, thin; two rows fit in each frame.
    let mut table = rule_table(4, 1, 0, 0);
    table.options.row_strokes = Some(row_pattern(1, 2, 3.0, 0.5));
    let composed = compose_two_fragments(table, 59.0);
    let (first, second) = (&composed.frames[0].tables[0], &composed.frames[1].tables[0]);
    let first_line = rule_across(first, first.cell(1, 0).unwrap().rect.y0, first.cell(1, 0).unwrap().rect).unwrap();
    let second_line = rule_across(second, second.cell(3, 0).unwrap().rect.y0, second.cell(3, 0).unwrap().rect).unwrap();
    assert!(second_line < first_line, "frame 2's first line is body line 2 (next run), not a restarted first run");
}

#[test]
fn metadata_free_native_and_legacy_edges_keep_top_and_left_suppression() {
    let mut table = Table::new(77, 2, 2, 0, 0, 100.0);
    table.options.border = CellStroke::none();
    let composed = compose_table(table.clone());
    assert_eq!(composed.frames[0].tables[0].strokes.len(), 4, "unmodified native grid control");
    // The metadata arrays also default to zero/false when reading legacy JSON. Older
    // native table.setCell code changed these strokes without setting any metadata.
    table.cell_mut(1, 0).unwrap().strokes[0] = CellStroke::none();
    table.cell_mut(0, 1).unwrap().strokes[1].color = designcraft_color::swatch::NONE.into();
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2);
    let hidden_top = fragment.cell(1, 0).unwrap().rect;
    let hidden_left = fragment.cell(0, 1).unwrap().rect;
    assert!(!fragment.strokes.iter().any(|s| s.a == Point::new(hidden_top.x0, hidden_top.y0) && s.b == Point::new(hidden_top.x1, hidden_top.y0)));
    assert!(!fragment.strokes.iter().any(|s| s.a == Point::new(hidden_left.x0, hidden_left.y0) && s.b == Point::new(hidden_left.x0, hidden_left.y1)));
    assert_no_overlapping_rules(fragment);
}

#[test]
fn equal_priority_visible_rules_keep_top_and_left_ownership() {
    let mut table = rule_table(2, 2, 0, 0);
    set_rule(&mut table, 0, 0, 2, 5.0, 0);
    set_rule(&mut table, 1, 0, 0, 2.0, 0);
    set_rule(&mut table, 0, 0, 3, 6.0, 0);
    set_rule(&mut table, 0, 1, 1, 3.0, 0);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2);
    assert_eq!(fragment.strokes[0].stroke.weight, 2.0);
    assert_eq!(fragment.strokes[1].stroke.weight, 3.0);
    assert_no_overlapping_rules(fragment);
}

#[test]
fn row_spanning_edge_resolves_each_neighbor_without_internal_rules() {
    let mut table = rule_table(2, 2, 0, 0);
    table.merge(CellRange::new(0, 0, 1, 0)).unwrap();
    set_rule(&mut table, 0, 0, 3, 1.0, 5);
    set_rule(&mut table, 0, 1, 1, 2.0, 6);
    set_rule(&mut table, 1, 1, 1, 3.0, 4);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2);
    let upper = fragment.strokes.iter().find(|s| s.stroke.weight == 2.0).unwrap();
    let lower = fragment.strokes.iter().find(|s| s.stroke.weight == 1.0).unwrap();
    assert_eq!(upper.a, Point::new(50.0, fragment.rect.y0));
    assert_eq!(upper.b, lower.a);
    assert_eq!(lower.b, Point::new(50.0, fragment.rect.y1));
    assert_no_overlapping_rules(fragment);
}

#[test]
fn column_spanning_edge_resolves_each_neighbor_without_internal_rules() {
    let mut table = rule_table(2, 2, 0, 0);
    table.merge(CellRange::new(0, 0, 0, 1)).unwrap();
    set_rule(&mut table, 0, 0, 2, 1.0, 5);
    set_rule(&mut table, 1, 0, 0, 2.0, 6);
    set_rule(&mut table, 1, 1, 0, 3.0, 4);
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 2);
    let left = fragment.strokes.iter().find(|s| s.stroke.weight == 2.0).unwrap();
    let right = fragment.strokes.iter().find(|s| s.stroke.weight == 1.0).unwrap();
    let y = fragment.cell(0, 0).unwrap().rect.y1;
    assert_eq!(left.a, Point::new(fragment.rect.x0, y));
    assert_eq!(left.b, right.a);
    assert_eq!(right.b, Point::new(fragment.rect.x1, y));
    assert_no_overlapping_rules(fragment);
}

#[test]
fn merged_winning_dashed_edge_stays_continuous_across_losing_neighbors() {
    let mut table = rule_table(2, 2, 0, 0);
    table.columns.iter_mut().for_each(|column| column.width = 45.0);
    table.merge(CellRange::new(1, 0, 1, 1)).unwrap();
    set_rule(&mut table, 1, 0, 0, 1.0, 1);
    table.cell_mut(1, 0).unwrap().strokes[0].kind = designcraft_doc::StrokeType::Dashed { pattern: vec![6.0, 4.0] };
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 1, "one winning source edge must retain one dash phase");
    let rule = &fragment.strokes[0];
    let merged = fragment.cell(1, 0).unwrap().rect;
    assert_eq!(rule.a, Point::new(merged.x0, merged.y0));
    assert_eq!(rule.b, Point::new(merged.x1, merged.y0));
    assert_eq!(rule.b.x - rule.a.x, 90.0);
    assert_no_overlapping_rules(fragment);
}

#[test]
fn merged_perimeter_keeps_four_continuous_strokes() {
    let mut table = rule_table(2, 2, 0, 0);
    table.merge(CellRange::new(0, 0, 1, 1)).unwrap();
    table.options.border.weight = 2.0;
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 4);
    assert_eq!(fragment.strokes.iter().filter(|s| s.a.y == s.b.y).count(), 2);
    assert_eq!(fragment.strokes.iter().filter(|s| s.a.x == s.b.x).count(), 2);
    assert_no_overlapping_rules(fragment);
}

#[test]
fn rtl_shared_rules_use_physical_edges_and_outer_borders() {
    let mut table = rule_table(1, 2, 0, 0);
    table.options.direction = designcraft_doc::TextDirection::RightToLeft;
    table.columns[0].width = 30.0;
    table.columns[1].width = 70.0;
    set_rule(&mut table, 0, 0, 1, 2.0, 9);
    set_rule(&mut table, 0, 1, 3, 4.0, 2);
    set_rule(&mut table, 0, 0, 3, 5.0, 3);
    table.cell_mut(0, 0).unwrap().border_overrides[3] = true;
    set_rule(&mut table, 0, 1, 1, 6.0, 4);
    table.cell_mut(0, 1).unwrap().border_overrides[1] = true;
    let composed = compose_table(table);
    let fragment = &composed.frames[0].tables[0];
    assert_eq!(fragment.strokes.len(), 3);
    for (x, weight) in [(0.0, 6.0), (70.0, 2.0), (100.0, 5.0)] {
        let rule = fragment.strokes.iter().find(|s| s.a.x == x && s.b.x == x).unwrap();
        assert_eq!(rule.stroke.weight, weight);
    }
    assert_no_overlapping_rules(fragment);
}

fn compose_two_fragments(table: Table, height: f64) -> ComposedStory {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (first, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, height), layer, "", ParaFormat::default()).unwrap();
    let (second, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 120.0, 200.0 + height), layer, "", ParaFormat::default()).unwrap();
    doc.thread(first, second).unwrap();
    doc.story_mut(sid).unwrap().insert_table(0, table);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    assert!(!composed.is_overset(), "overset at {:?}", composed.overset_at);
    assert_eq!(composed.frames[0].tables.len(), 1);
    assert_eq!(composed.frames[1].tables.len(), 1);
    composed
}

#[test]
fn repeated_header_and_footer_rules_resolve_displayed_fragment_neighbors() {
    let mut table = rule_table(4, 2, 1, 1);
    table.merge(CellRange::new(0, 0, 0, 1)).unwrap();
    table.merge(CellRange::new(5, 0, 5, 1)).unwrap();
    set_rule(&mut table, 0, 0, 2, 1.0, 2);
    set_rule(&mut table, 5, 0, 0, 2.0, 3);
    // Keep 19 points for the anchor's trailing empty paragraph, still below the
    // 100 points needed to fit a third body row plus the header and footer.
    let composed = compose_two_fragments(table, 99.0);
    for (i, frame) in composed.frames.iter().enumerate() {
        let fragment = &frame.tables[0];
        let header = fragment.cell(0, 0).unwrap();
        let footer = fragment.cell(5, 0).unwrap();
        assert_eq!(header.repeated, i == 1);
        assert_eq!(footer.repeated, i == 0);
        assert_eq!(fragment.strokes.len(), 2);
        let header_rules: Vec<_> = fragment.strokes.iter().filter(|s| s.a.y == header.rect.y1 && s.b.y == header.rect.y1).collect();
        let footer_rules: Vec<_> = fragment.strokes.iter().filter(|s| s.a.y == footer.rect.y0 && s.b.y == footer.rect.y0).collect();
        assert_eq!(header_rules.len(), 1);
        assert!(header_rules.iter().all(|s| s.stroke.weight == 1.0));
        assert_eq!(footer_rules.len(), 1);
        assert!(footer_rules.iter().all(|s| s.stroke.weight == 2.0));
        assert_no_overlapping_rules(fragment);
    }
    assert!(composed.frames[0].tables[0].cell(1, 0).is_some());
    assert!(composed.frames[1].tables[0].cell(3, 0).is_some());
}

#[test]
fn fragment_boundary_does_not_resolve_against_an_undisplayed_neighbor() {
    let mut table = rule_table(4, 1, 0, 0);
    set_rule(&mut table, 1, 0, 2, 3.0, 5);
    table.cell_mut(1, 0).unwrap().border_overrides[2] = true;
    set_rule(&mut table, 2, 0, 0, 4.0, 6);
    table.cell_mut(2, 0).unwrap().border_overrides[0] = true;
    // Two rows fit in each frame; leave room for the trailing empty paragraph.
    let composed = compose_two_fragments(table, 59.0);
    let first = &composed.frames[0].tables[0];
    let second = &composed.frames[1].tables[0];
    assert_eq!(first.strokes.len(), 1);
    assert_eq!(first.strokes[0].stroke.weight, 3.0);
    assert_eq!(first.strokes[0].a.y, first.rect.y1);
    assert_eq!(second.strokes.len(), 1);
    assert_eq!(second.strokes[0].stroke.weight, 4.0);
    assert_eq!(second.strokes[0].a.y, second.rect.y0);
}

#[test]
fn hit_table_edge_resolves_ltr_rtl_merged_repeated_small_and_hostile() {
    for rtl in [false, true] {
        let mut table = rule_table(3, 3, 0, 0);
        if rtl {
            table.options.direction = designcraft_doc::TextDirection::RightToLeft;
        }
        for (i, w) in [30.0, 40.0, 50.0].into_iter().enumerate() {
            table.columns[i].width = w;
        }
        // Merged cells along the top edge and start edge must still resolve individual tracks.
        table.merge(CellRange::new(0, 0, 0, 1)).unwrap();
        table.merge(CellRange::new(1, 0, 2, 0)).unwrap();
        let map = std::collections::BTreeMap::from([(table.id, Arc::new(table.clone()))]);
        let composed = compose_table(table);
        let frag = &composed.frames[0].tables[0];
        let r = frag.rect;
        let start_x = if rtl { r.x1 } else { r.x0 };
        let end_x = if rtl { r.x0 } else { r.x1 };
        let inward = if rtl { -1.0 } else { 1.0 };
        let col_mid = |c: usize| -> f64 {
            let offsets = [15.0, 50.0, 95.0];
            if rtl { r.x1 - offsets[c] } else { r.x0 + offsets[c] }
        };
        let hit = |p: Point| hit_table_edge(&composed, 0, &map, p, 4.0);
        // Column hits (both outside top edge and slightly inside).
        for col in 0..3 {
            assert_eq!(hit(Point::new(col_mid(col), r.y0 - 2.0)).map(|h| h.edge), Some(TableEdge::Column(col)), "rtl={rtl} col={col}");
            assert_eq!(hit(Point::new(col_mid(col), r.y0 + 1.5)).map(|h| h.edge), Some(TableEdge::Column(col)), "rtl={rtl} inner col={col}");
        }
        // Row hits (both outside start edge and slightly inside).
        for row in 0..3 {
            let y = r.y0 + row as f64 * 20.0 + 10.0;
            assert_eq!(hit(Point::new(start_x - 2.0 * inward, y)).map(|h| h.edge), Some(TableEdge::Row(row)), "rtl={rtl} row={row}");
            assert_eq!(hit(Point::new(start_x + 1.5 * inward, y)).map(|h| h.edge), Some(TableEdge::Row(row)), "rtl={rtl} inner row={row}");
        }
        // Top-start corner selects the whole table.
        assert_eq!(hit(Point::new(start_x - 2.0 * inward, r.y0 - 2.0)).map(|h| h.edge), Some(TableEdge::Table), "rtl={rtl} corner");
        // Interior, end edge, bottom edge, and top-end corner must miss.
        assert_eq!(hit(Point::new(col_mid(1), r.y0 + 10.0)), None);
        assert_eq!(hit(Point::new(end_x, r.y0 + 10.0)), None);
        assert_eq!(hit(Point::new(col_mid(1), r.y1)), None);
        assert_eq!(hit(Point::new(end_x + 2.0 * inward, r.y0 - 2.0)), None);
        // Hostile inputs never hit or panic.
        for bad in [Point::new(f64::NAN, 0.0), Point::new(0.0, f64::INFINITY)] {
            assert_eq!(hit(bad), None);
        }
        for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(hit_table_edge(&composed, 0, &map, Point::new(col_mid(0), r.y0 - 1.0), tol), None);
        }
    }

    // Small cells clamp inner reach to 25% of track size so cell centers remain interior.
    let mut small = rule_table(1, 1, 0, 0);
    small.columns[0].width = 8.0;
    small.rows[0].height = 10.0;
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, 200.0), layer, "", ParaFormat::default()).unwrap();
    doc.story_mut(sid).unwrap().insert_table(0, small);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    let frag = &composed.frames[0].tables[0];
    let map = doc.story(sid).unwrap().tables.clone();
    assert_eq!(hit_table_edge(&composed, 0, &map, frag.rect.center(), 8.0), None);
    assert_eq!(
        hit_table_edge(&composed, 0, &map, Point::new(frag.rect.center().x, frag.rect.y0 - 2.0), 8.0).map(|h| h.edge),
        Some(TableEdge::Column(0))
    );

    // Continuation fragment with repeated header row resolves both repeated header and body rows.
    let mut multi = rule_table(4, 2, 1, 0);
    multi.columns.iter_mut().for_each(|c| c.width = 40.0);
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (f1, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, 65.0), layer, "", ParaFormat::default()).unwrap();
    let (f2, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 120.0, 300.0), layer, "", ParaFormat::default()).unwrap();
    doc.thread(f1, f2).unwrap();
    doc.story_mut(sid).unwrap().insert_table(0, multi);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    let map = doc.story(sid).unwrap().tables.clone();
    let frag2 = &composed.frames[1].tables[0];
    assert!(frag2.cell(0, 0).unwrap().repeated);
    assert_eq!(
        hit_table_edge(&composed, 1, &map, Point::new(frag2.rect.x0 - 2.0, frag2.rect.y0 + 10.0), 4.0).map(|h| h.edge),
        Some(TableEdge::Row(0))
    );
    let body_row = frag2.rows[0].0;
    let body_y = (frag2.rows[0].1 + frag2.rows[0].2) / 2.0;
    assert_eq!(hit_table_edge(&composed, 1, &map, Point::new(frag2.rect.x0 - 2.0, body_y), 4.0).map(|h| h.edge), Some(TableEdge::Row(body_row)));

    // Inverted fragment bounds must return `None` instead of panicking in `f64::clamp`.
    let mut inverted = frag2.clone();
    std::mem::swap(&mut inverted.rect.y0, &mut inverted.rect.y1);
    assert_eq!(table_row_at_y(&inverted, body_y, true), None);

    assert_merged_repeated_row_edges();
}

fn assert_merged_repeated_row_edges() {
    // Vertically merged repeated header and footer rows must resolve each logical row band individually.
    let mut merged_repeat = rule_table(3, 2, 2, 2);
    merged_repeat.columns.iter_mut().for_each(|c| c.width = 40.0);
    merged_repeat.options.repeat_header = true;
    merged_repeat.options.repeat_footer = true;
    merged_repeat.merge(CellRange::new(0, 0, 1, 0)).unwrap();
    merged_repeat.merge(CellRange::new(0, 1, 1, 1)).unwrap();
    merged_repeat.merge(CellRange::new(5, 0, 6, 0)).unwrap();
    merged_repeat.merge(CellRange::new(5, 1, 6, 1)).unwrap();
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (f1, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, 110.0), layer, "", ParaFormat::default()).unwrap();
    let (f2, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 120.0, 360.0), layer, "", ParaFormat::default()).unwrap();
    doc.thread(f1, f2).unwrap();
    doc.story_mut(sid).unwrap().insert_table(0, merged_repeat);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    let map = doc.story(sid).unwrap().tables.clone();
    let m_frag1 = &composed.frames[0].tables[0];
    let m_frag2 = &composed.frames[1].tables[0];
    assert!(m_frag2.cell(0, 0).unwrap().repeated);
    assert!(m_frag2.cell(1, 0).is_none(), "vertical merge leaves only owner row 0 in placed cells");
    for (row_idx, offset) in [(0, 10.0), (1, 30.0)] {
        assert_eq!(
            hit_table_edge(&composed, 1, &map, Point::new(m_frag2.rect.x0 - 2.0, m_frag2.rect.y0 + offset), 4.0).map(|h| h.edge),
            Some(TableEdge::Row(row_idx)),
            "repeated header row {row_idx} in frag2"
        );
    }
    assert!(m_frag1.cell(5, 0).unwrap().repeated);
    assert!(m_frag1.cell(6, 0).is_none(), "vertical merge leaves only owner row 5 in placed footer cells");
    let footer_start_y = m_frag1.cell(5, 0).unwrap().rect.y0;
    for (row_idx, offset) in [(5, 10.0), (6, 30.0)] {
        assert_eq!(
            hit_table_edge(&composed, 0, &map, Point::new(m_frag1.rect.x0 - 2.0, footer_start_y + offset), 4.0).map(|h| h.edge),
            Some(TableEdge::Row(row_idx)),
            "repeated footer row {row_idx} in frag1"
        );
    }
    assert_adjacent_table_blocks_edge_hit();
    assert_overlapping_front_table_edge_hits();
}

fn assert_adjacent_table_blocks_edge_hit() {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, 200.0), layer, "", ParaFormat::default()).unwrap();
    let mut ta = rule_table(2, 2, 0, 0);
    ta.id = 77;
    let mut tb = rule_table(2, 2, 0, 0);
    tb.id = 78;
    doc.story_mut(sid).unwrap().insert_table(0, ta);
    let end = doc.story(sid).unwrap().len();
    doc.story_mut(sid).unwrap().insert_table(end, tb);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    let map = doc.story(sid).unwrap().tables.clone();
    let frag_a = &composed.frames[0].tables[0];
    let frag_b = &composed.frames[0].tables[1];
    let tol = (frag_b.rect.y0 - frag_a.rect.y1).max(0.0) + 4.0;
    let p_in_a = Point::new(frag_a.cell(1, 1).unwrap().rect.center().x, frag_a.rect.y1 - 1.5);
    assert_eq!(hit_table_edge(&composed, 0, &map, p_in_a, tol), None);
    let on_b_top = hit_table_edge(&composed, 0, &map, Point::new(frag_b.cell(0, 1).unwrap().rect.center().x, frag_b.rect.y0 + 0.5), 4.0);
    assert_eq!(on_b_top.map(|h| (h.table, h.edge)), Some((78, TableEdge::Column(1))));
}

fn assert_overlapping_front_table_edge_hits() {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (fid, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 240.0, 50.0), layer, "", ParaFormat::default()).unwrap();
    doc.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let mut ta = rule_table(2, 2, 0, 0);
    for c in &mut ta.columns {
        c.width = 110.0;
    }
    let mut tb = rule_table(2, 2, 0, 0);
    tb.id = 78;
    doc.story_mut(sid).unwrap().insert_table(0, ta);
    let end = doc.story(sid).unwrap().len();
    doc.story_mut(sid).unwrap().insert_table(end, tb);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    assert_eq!(composed.frames[0].tables.len(), 2);
    let frag_a = &composed.frames[0].tables[0];
    let frag_b = &composed.frames[0].tables[1];
    let p = Point::new(frag_b.cell(0, 0).unwrap().rect.center().x, frag_b.rect.y0 + 0.5);
    assert!(frag_a.rect.contains(p) && frag_b.rect.contains(p), "expected frag_a and frag_b to overlap at {p:?}");
    let map = doc.story(sid).unwrap().tables.clone();
    assert_eq!(hit_table_edge(&composed, 0, &map, p, 4.0).map(|h| (h.table, h.edge)), Some((78, TableEdge::Column(0))));
    let p_only_a = Point::new(frag_a.cell(0, 0).unwrap().rect.center().x, frag_a.rect.y0 + 0.5);
    assert_eq!(hit_table_edge(&composed, 0, &map, p_only_a, 4.0).map(|h| (h.table, h.edge)), Some((77, TableEdge::Column(0))));
}

fn assert_no_overlapping_gridlines(gridlines: &[(Point, Point)]) {
    for (i, &(a0, a1)) in gridlines.iter().enumerate() {
        assert!(a0 != a1, "zero-length gridline: {a0:?}");
        assert!(a0.x == a1.x || a0.y == a1.y, "non-axis gridline: {a0:?} -> {a1:?}");
        for &(b0, b1) in &gridlines[i + 1..] {
            let h_overlap = a0.y == a1.y && a0.y == b0.y && b0.y == b1.y && a0.x.max(b0.x) < a1.x.min(b1.x);
            let v_overlap = a0.x == a1.x && a0.x == b0.x && b0.x == b1.x && a0.y.max(b0.y) < a1.y.min(b1.y);
            assert!(!h_overlap && !v_overlap, "overlapping gridlines: ({a0:?},{a1:?}) vs ({b0:?},{b1:?})");
        }
    }
}

#[test]
fn unstroked_cell_boundaries_emit_coalesced_gridlines_only_where_no_stroke_draws() {
    // 1) Default bordered table emits no gridlines.
    let bordered = Table::new(77, 2, 3, 0, 0, 120.0);
    let frag = &compose_table(bordered).frames[0].tables[0];
    assert!(!frag.strokes.is_empty());
    assert!(frag.gridlines.is_empty(), "bordered table needs no fallback gridlines");

    // 2) Borderless via 0 pt weight, [None] swatch, or non-finite weight emits 3 horizontal + 4 vertical coalesced lines.
    for stroke in [
        CellStroke::none(),
        CellStroke { color: designcraft_color::swatch::NONE.into(), ..Default::default() },
        CellStroke { weight: f64::NAN, ..Default::default() },
    ] {
        let mut table = rule_table(2, 3, 0, 0);
        table.options.border = stroke.clone();
        for cell in &mut table.cells {
            cell.strokes = std::array::from_fn(|_| stroke.clone());
            cell.border_overrides = [true; 4];
            cell.stroke_defined = [true; 4];
        }
        let frag = &compose_table(table).frames[0].tables[0];
        assert!(frag.strokes.is_empty(), "expected no visible strokes for {stroke:?}");
        assert_eq!(frag.gridlines.len(), 7, "2x3 table has 3 horizontal + 4 vertical coalesced gridlines: {:?}", frag.gridlines);
        assert_no_overlapping_gridlines(&frag.gridlines);
        let h_len: f64 = frag.gridlines.iter().filter(|(a, b)| a.y == b.y).map(|(a, b)| (b.x - a.x).abs()).sum();
        let v_len: f64 = frag.gridlines.iter().filter(|(a, b)| a.x == b.x).map(|(a, b)| (b.y - a.y).abs()).sum();
        assert!((h_len - 3.0 * frag.rect.width()).abs() < 1e-6);
        assert!((v_len - 4.0 * frag.rect.height()).abs() < 1e-6);
    }

    // 3) Partial borders: 1 pt horizontal rules + 0 pt vertical rules put only vertical edges in gridlines.
    let mut partial = rule_table(2, 2, 0, 0);
    for r in 0..2 {
        for c in 0..2 {
            for side in [0, 2] {
                set_rule(&mut partial, r, c, side, 1.0, 0);
                partial.cell_mut(r, c).unwrap().border_overrides[side] = true;
            }
            for side in [1, 3] {
                partial.cell_mut(r, c).unwrap().border_overrides[side] = true;
                partial.cell_mut(r, c).unwrap().stroke_defined[side] = true;
            }
        }
    }
    let frag = &compose_table(partial).frames[0].tables[0];
    assert!(frag.strokes.iter().all(|s| s.a.y == s.b.y), "only horizontal strokes");
    assert_eq!(frag.gridlines.len(), 3, "three full-height vertical gridlines");
    assert!(frag.gridlines.iter().all(|(a, b)| a.x == b.x && a.y == frag.rect.y0 && b.y == frag.rect.y1));
}

#[test]
fn merged_and_bottom_justified_borderless_tables_keep_accurate_gridlines() {
    for rtl in [false, true] {
        let mut table = rule_table(2, 2, 0, 0);
        if rtl {
            table.options.direction = designcraft_doc::TextDirection::RightToLeft;
        }
        table.columns[0].width = 30.0;
        table.columns[1].width = 70.0;
        table.merge(CellRange::new(0, 0, 0, 1)).unwrap();
        for cell in &mut table.cells {
            cell.border_overrides = [true; 4];
            cell.stroke_defined = [true; 4];
        }
        let frag = &compose_table(table).frames[0].tables[0];
        assert!(frag.strokes.is_empty());
        assert_no_overlapping_gridlines(&frag.gridlines);
        // Inner vertical boundary between col 0 and col 1 exists only on row 1 (not inside row 0's merged span).
        let split_x = if rtl { frag.rect.x1 - 30.0 } else { frag.rect.x0 + 30.0 };
        let inner_v: Vec<_> = frag.gridlines.iter().filter(|(a, b)| a.x == b.x && (a.x - split_x).abs() < 1e-6).collect();
        let row1_y0 = frag.cell(1, 0).unwrap().rect.y0;
        assert_eq!(inner_v, [&(Point::new(split_x, row1_y0), Point::new(split_x, frag.rect.y1))]);
    }

    // Bottom-justified frame shifts gridlines with the table fragment.
    let mut table = rule_table(1, 1, 0, 0);
    table.cell_mut(0, 0).unwrap().border_overrides = [true; 4];
    table.cell_mut(0, 0).unwrap().stroke_defined = [true; 4];
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (fid, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 300.0), layer, "", ParaFormat::default()).unwrap();
    doc.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = VerticalJustification::Bottom;
    doc.story_mut(sid).unwrap().insert_table(0, table);
    let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
    let frag = &composed.frames[0].tables[0];
    assert!(frag.rect.y0 > 200.0);
    assert_eq!(frag.gridlines.len(), 4);
    assert!(frag.gridlines.iter().all(|(a, b)| a.y >= frag.rect.y0 - 1e-6 && b.y <= frag.rect.y1 + 1e-6));
}

#[test]
fn zero_height_row_emits_single_coincident_gridline_without_merging_across_gaps() {
    // 1) Zero-height first row must not emit duplicate coincident top horizontal gridlines.
    let mut table = rule_table(2, 1, 0, 0);
    table.rows[0].mode = RowHeightMode::Exactly;
    table.rows[0].height = 0.0;
    table.rows[1].mode = RowHeightMode::Exactly;
    table.rows[1].height = 20.0;
    for cell in &mut table.cells {
        cell.border_overrides = [true; 4];
        cell.stroke_defined = [true; 4];
    }
    let frag = &compose_table(table).frames[0].tables[0];
    assert!(frag.strokes.is_empty());
    assert_no_overlapping_gridlines(&frag.gridlines);
    let h: Vec<_> = frag.gridlines.iter().filter(|(a, b)| a.y == b.y).copied().collect();
    let v: Vec<_> = frag.gridlines.iter().filter(|(a, b)| a.x == b.x).copied().collect();
    assert_eq!(h.len(), 2, "expected top emitted once + bottom: {h:?}");
    assert_eq!(v.len(), 2, "expected left + right: {v:?}");

    // 2) Gaps at a shared coordinate separated by a visible stroke stay separate spans.
    let mut gapped = rule_table(2, 3, 0, 0);
    gapped.rows[0].mode = RowHeightMode::Exactly;
    gapped.rows[0].height = 0.0;
    gapped.rows[1].mode = RowHeightMode::Exactly;
    gapped.rows[1].height = 20.0;
    for r in 0..2 {
        for c in 0..3 {
            gapped.cell_mut(r, c).unwrap().border_overrides = [true; 4];
            gapped.cell_mut(r, c).unwrap().stroke_defined = [true; 4];
        }
    }
    set_rule(&mut gapped, 0, 1, 0, 1.0, 5);
    set_rule(&mut gapped, 0, 1, 2, 1.0, 5);
    set_rule(&mut gapped, 1, 1, 0, 1.0, 5);
    let frag = &compose_table(gapped).frames[0].tables[0];
    assert_no_overlapping_gridlines(&frag.gridlines);
    let top_h: Vec<_> = frag.gridlines.iter().filter(|(a, b)| a.y == b.y && (a.y - frag.rect.y0).abs() < 1e-6).copied().collect();
    assert_eq!(top_h.len(), 2, "cols 0 and 2 remain separated across col 1's visible stroke: {top_h:?}");
    assert!(top_h[0].1.x < top_h[1].0.x);

    // 3) Disjoint spans on nearly coincident lines (5e-10 apart) are not dropped.
    let mut near = vec![(Point::new(80.0, 0.0), Point::new(100.0, 0.0)), (Point::new(0.0, 5e-10), Point::new(20.0, 5e-10))];
    coalesce_gridlines(&mut near);
    assert_eq!(near.len(), 2, "nearly coincident disjoint spans must both be preserved: {near:?}");

    // 4) Zero-height first row with visible top perimeter and borderless interior leaves no gridline on top of the visible stroke.
    let mut top_vis = rule_table(2, 1, 0, 0);
    top_vis.rows[0].mode = RowHeightMode::Exactly;
    top_vis.rows[0].height = 0.0;
    top_vis.rows[1].mode = RowHeightMode::Exactly;
    top_vis.rows[1].height = 20.0;
    for cell in &mut top_vis.cells {
        cell.border_overrides = [true; 4];
        cell.stroke_defined = [true; 4];
    }
    set_rule(&mut top_vis, 0, 0, 0, 1.0, 5);
    let frag = &compose_table(top_vis).frames[0].tables[0];
    assert!(
        !frag.gridlines.iter().any(|(a, b)| a.y == b.y && (a.y - frag.rect.y0).abs() < 1e-6),
        "visible top perimeter must suppress coincident interior boundary gridline: {:?}",
        frag.gridlines
    );

    // Partial top perimeter on col 1 only: middle span is subtracted while cols 0 and 2 keep their gridlines.
    let mut partial_top = rule_table(2, 3, 0, 0);
    partial_top.rows[0].mode = RowHeightMode::Exactly;
    partial_top.rows[0].height = 0.0;
    partial_top.rows[1].mode = RowHeightMode::Exactly;
    partial_top.rows[1].height = 20.0;
    for cell in &mut partial_top.cells {
        cell.border_overrides = [true; 4];
        cell.stroke_defined = [true; 4];
    }
    set_rule(&mut partial_top, 0, 1, 0, 1.0, 5);
    let frag = &compose_table(partial_top).frames[0].tables[0];
    assert_no_overlapping_gridlines(&frag.gridlines);
    let top_h: Vec<_> = frag.gridlines.iter().filter(|(a, b)| a.y == b.y && (a.y - frag.rect.y0).abs() < 1e-6).copied().collect();
    assert_eq!(top_h.len(), 2, "cols 0 and 2 keep guides while col 1's visible stroke is subtracted: {top_h:?}");
    let col1 = frag.cell(0, 1).unwrap().rect;
    assert!((top_h[0].1.x - col1.x0).abs() < 1e-6 && (top_h[1].0.x - col1.x1).abs() < 1e-6);
}

#[test]
fn subtract_gridline_spans_preserves_disjoint_and_coincident_boundaries() {
    // Alternating disjoint guides and touching occluders along one edge.
    let mut guides = Vec::new();
    let mut occluders = Vec::new();
    for i in 0..64 {
        let x0 = (i * 20) as f64;
        guides.push((Point::new(x0, 0.0), Point::new(x0 + 10.0, 0.0)));
        occluders.push((Point::new(x0 + 10.0, 0.0), Point::new(x0 + 20.0, 0.0)));
    }
    let expected = guides.clone();
    subtract_gridline_spans(&mut guides, &occluders);
    assert_eq!(guides, expected, "touching occluders must preserve every disjoint guide");

    // Wide occluder spanning multiple disjoint guides, exact coincident removal,
    // unrelated fixed coordinates before/after, and a distinct nearby line (5e-10).
    let mut multi = vec![
        (Point::new(0.0, -0.0), Point::new(10.0, -0.0)),
        (Point::new(20.0, 0.0), Point::new(30.0, 0.0)),
        (Point::new(40.0, 0.0), Point::new(50.0, 0.0)),
        (Point::new(60.0, 0.0), Point::new(70.0, 0.0)),
        (Point::new(0.0, 5e-10), Point::new(70.0, 5e-10)),
        (Point::new(10.0, 10.0), Point::new(10.0, 110.0)),
    ];
    let occ = vec![
        (Point::new(0.0, -5.0), Point::new(80.0, -5.0)),
        (Point::new(5.0, 0.0), Point::new(45.0, 0.0)),
        (Point::new(60.0, 0.0), Point::new(70.0, 0.0)),
        (Point::new(0.0, 25.0), Point::new(80.0, 25.0)),
        (Point::new(10.0, 20.0), Point::new(10.0, 40.0)),
        (Point::new(10.0, 70.0), Point::new(10.0, 90.0)),
    ];
    subtract_gridline_spans(&mut multi, &occ);
    assert_eq!(
        multi,
        vec![
            (Point::new(0.0, 0.0), Point::new(5.0, 0.0)),
            (Point::new(45.0, 0.0), Point::new(50.0, 0.0)),
            (Point::new(0.0, 5e-10), Point::new(70.0, 5e-10)),
            (Point::new(10.0, 10.0), Point::new(10.0, 20.0)),
            (Point::new(10.0, 40.0), Point::new(10.0, 70.0)),
            (Point::new(10.0, 90.0), Point::new(10.0, 110.0)),
        ]
    );
}
