//! Frame grids: grid-aligned paragraphs set their lines on the grid's rows, as InDesign does
//! (measured with 12 pt cells and a 6 pt line aki: rows 18 pt apart, 12 pt high).

use designcraft_doc::FrameGrid;
use designcraft_doc::cjk::CharacterAlignment as R;

use super::*;

const EPS: f64 = 1e-6;

/// Composed lines of `text` in a frame grid story of 12 pt cells and 6 pt line aki, after `edit`;
/// with the frame's rows.
fn grid_lines(text: &str, para: ParaAttrs, edit: impl FnOnce(&mut Document, StoryId)) -> (Vec<Line>, FrameRows) {
    grid_lines_from(0.0, text, para, edit)
}

/// [`grid_lines`] with the first baseline `first` below the frame top (a fixed offset, so the
/// test font's ascent doesn't move it).
fn grid_lines_from(first: f64, text: &str, para: ParaAttrs, edit: impl FnOnce(&mut Document, StoryId)) -> (Vec<Line>, FrameRows) {
    grid_lines_with(designcraft_doc::FirstBaseline::Fixed, first, text, para, edit)
}

/// [`grid_lines`] with the frame's first baseline offset `fb` and its minimum `min`.
fn grid_lines_with(
    fb: designcraft_doc::FirstBaseline,
    min: f64,
    text: &str,
    para: ParaAttrs,
    edit: impl FnOnce(&mut Document, StoryId),
) -> (Vec<Line>, FrameRows) {
    let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 400.0), para);
    d.story_mut(sid).unwrap().frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
    if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
        tf.options.first_baseline = fb;
        tf.options.first_baseline_min = min;
    }
    edit(&mut d, sid);
    let rows = frame_specs(&d, sid)[0].frame_grid.expect("a frame grid frame has rows");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    (all_lines(&cs).into_iter().cloned().collect(), rows)
}

fn aligned(r: R) -> ParaAttrs {
    ParaAttrs { grid_align: Some(GridAlign::AllLines), grid_reference: Some(r), ..Default::default() }
}

/// A line's em box (top, bottom), y down, as the composer measures it for grid alignment: its
/// largest glyph's em, where its face has it.
fn em_box(l: &Line) -> (f64, f64) {
    let g = l.glyphs.iter().max_by(|a, b| a.sy.abs().total_cmp(&b.sy.abs())).unwrap();
    let (a, b) = g.face.vertical_metrics();
    let em = g.face.units_per_em() * g.sy.abs();
    let base = l.baseline + g.y;
    // Where the font declares its em box; else split by its ascent and descent.
    let top = g.face.ideographic_em_box().map_or(em * a / (a + b), |e| e.0 / g.face.units_per_em() * em);
    (base - top, base - top + em)
}

fn em_centre_of(l: &Line) -> f64 {
    let (t, b) = em_box(l);
    (t + b) / 2.0
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < EPS
}

#[test]
fn a_paragraphs_grid_alignment_puts_its_lines_on_the_rows() {
    for (r, at) in [(R::EmTop, 0.0), (R::EmCenter, 6.0), (R::EmBottom, 12.0)] {
        let (lines, rows) = grid_lines("AB\nCD\nEF", aligned(r), |_, _| {});
        assert_eq!(lines.len(), 3);
        let y: Vec<f64> = lines
            .iter()
            .map(|l| {
                let (t, b) = em_box(l);
                match r {
                    R::EmTop => t,
                    R::EmCenter => (t + b) / 2.0,
                    _ => b,
                }
            })
            .collect();
        // Each line on a row, one row after the other: the rows are farther apart than the leading.
        for (k, w) in y.windows(2).enumerate() {
            assert!(close(w[1] - w[0], rows.pitch), "{r:?} line {k}: {y:?}");
        }
        assert!(close(y[0], rows.top + at), "{r:?} on the first row's {at}: {y:?}");
    }
}

#[test]
fn the_first_line_is_on_the_first_row_with_an_ascent_first_baseline() {
    // InDesign: Ascent, Em Box Height and a 0 fixed offset all put a 12 pt line on the first row,
    // even in a face whose ascender reaches above its em box; Leading puts it on the second.
    for (fb, row) in [
        (designcraft_doc::FirstBaseline::Ascent, 0.0),
        (designcraft_doc::FirstBaseline::EmboxHeight, 0.0),
        (designcraft_doc::FirstBaseline::Leading, 1.0),
    ] {
        let (lines, rows) = grid_lines_with(fb, 0.0, "漢字", aligned(R::EmCenter), |_, _| {});
        let want = rows.top + row * rows.pitch + rows.cell / 2.0;
        assert!(close(em_centre_of(&lines[0]), want), "{fb:?}: {} not {want}", em_centre_of(&lines[0]));
    }
}

/// Lines of a `size` pt heading and a 12 pt body aligned by `r`, the heading's em box top on the
/// frame top before the grid moves it (InDesign's Em Box Height first baseline in a frame grid).
fn heading(size: f64, r: R) -> (Vec<Line>, FrameRows) {
    let big = move |d: &mut Document, sid: StoryId| d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.size = Some(size));
    let (probe, _) = grid_lines_from(0.0, "Head\nBody", ParaAttrs::default(), big);
    let above = probe[0].baseline - em_box(&probe[0]).0;
    grid_lines_from(above, "Head\nBody", aligned(r), big)
}

#[test]
fn a_heading_larger_than_a_cell_takes_the_first_rows_its_em_box_needs() {
    // 20 pt in 12 pt cells: rows 0–1 (0..30), centred at 15, though its natural em centre (10) is
    // below the first row's (6); the body goes on row 2 (centre 42).
    let (lines, rows) = heading(20.0, R::EmCenter);
    let (head, body) = (em_centre_of(&lines[0]), em_centre_of(&lines[1]));
    assert!(close(head, rows.top + 15.0), "{head}");
    assert!(close(body, rows.top + 2.0 * rows.pitch + 6.0), "{body}");
    // 40 pt: three rows (0..48), centred at 24.
    let (lines, rows) = heading(40.0, R::EmCenter);
    assert!(close(em_centre_of(&lines[0]), rows.top + 24.0), "{}", em_centre_of(&lines[0]));
    assert!(close(em_centre_of(&lines[1]), rows.top + 3.0 * rows.pitch + 6.0));
    // Em box bottom: a 30 pt heading's bottom on the second row's bottom (30), where it already is.
    let (lines, rows) = heading(30.0, R::EmBottom);
    assert!(close(em_box(&lines[0]).1, rows.top + rows.pitch + rows.cell), "{:?}", em_box(&lines[0]));
}

#[test]
fn icf_alignment_puts_the_em_box_edge_on_the_cells_icf_whatever_the_size() {
    // InDesign: 6 to 30 pt text with ICF Top all start the same way into a 12 pt cell.
    let top = |size: f64| {
        let (lines, rows) = heading(size, R::IcfTop);
        em_box(&lines[0]).0 - rows.top
    };
    let (small, large) = (top(8.0), top(20.0));
    assert!(close(small, large), "{small} {large}");
    assert!(small > 0.0 && small < 0.5 * 12.0, "inside the cell: {small}");
    // ICF Bottom: the em box bottom as far above the cell's bottom as ICF Top is below its top.
    let (lines, rows) = heading(8.0, R::IcfBottom);
    let below = rows.top + rows.cell - em_box(&lines[0]).1;
    assert!(close(below, small), "{below} {small}");
}

#[test]
fn roman_baseline_alignment_puts_the_baseline_on_the_last_rows_baseline() {
    // A 20 pt line takes rows 0–1; its baseline goes where a cell-sized em box on row 1 has its own.
    let (lines, rows) = heading(20.0, R::Baseline);
    let (top, bottom) = em_box(&lines[0]);
    let roman = (lines[0].baseline - top) / (bottom - top);
    assert!(close(lines[0].baseline, rows.top + rows.pitch + roman * rows.cell), "{} {roman}", lines[0].baseline);
}

#[test]
fn gyoudori_given_is_used_as_given() {
    // Three rows for a 12 pt line: centred on the middle row; one row for a 20 pt line, even though
    // its em box overflows it. Measured in InDesign under an Em Box Height first baseline.
    let embox = designcraft_doc::FirstBaseline::EmboxHeight;
    let (lines, rows) = grid_lines_with(embox, 0.0, "Head\nBody", aligned(R::EmCenter), |d, sid| {
        d.story_mut(sid).unwrap().format_paras(0..4, |p| p.para.grid_gyoudori = Some(3));
    });
    assert!(close(em_centre_of(&lines[0]), rows.top + rows.pitch + 6.0));
    assert!(close(em_centre_of(&lines[1]), rows.top + 3.0 * rows.pitch + 6.0));
    let (lines, rows) = grid_lines_with(embox, 0.0, "Head\nBody", aligned(R::EmCenter), |d, sid| {
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..4, |f| f.over.size = Some(20.0));
        st.format_paras(0..4, |p| p.para.grid_gyoudori = Some(1));
    });
    assert!(close(em_centre_of(&lines[0]), rows.top + 6.0));
    assert!(close(em_centre_of(&lines[1]), rows.top + rows.pitch + 6.0));
}

#[test]
fn a_paragraph_aligned_higher_in_its_row_takes_the_next_row() {
    // Em Box Bottom, then Em Box Top (and the reverse, and Roman Baseline after Em Box Top): the
    // second paragraph goes on the row after the first, not one row further.
    for (a, b) in [(R::EmBottom, R::EmTop), (R::EmTop, R::EmBottom), (R::EmTop, R::Baseline), (R::Baseline, R::EmTop)] {
        let (lines, rows) = grid_lines("AB\nCD", aligned(a), |d, sid| {
            d.story_mut(sid).unwrap().format_paras(3..5, |p| p.para.grid_reference = Some(b));
        });
        let tops: Vec<f64> = lines.iter().map(|l| ((em_box(l).0 - rows.top) / rows.pitch).round()).collect();
        assert_eq!(tops, [0.0, 1.0], "{a:?} then {b:?}");
    }
}

#[test]
fn an_empty_paragraph_takes_the_rows_its_marks_em_box_needs() {
    // InDesign: an empty paragraph whose mark is 36 pt takes three 12 pt rows (18 pt apart), so
    // the next line starts below them.
    let first_row_after = |mark: f64| {
        let (lines, rows) = grid_lines("AB\n\nCD", aligned(R::EmCenter), |d, sid| {
            // Leading below a cell, so only the em box can make the mark take more rows.
            d.story_mut(sid).unwrap().format_chars(3..4, |f| {
                f.over.size = Some(mark);
                f.over.leading = Some(designcraft_doc::Leading::Points(6.0));
            });
        });
        let last = lines.last().unwrap();
        ((em_box(last).0 - rows.top) / rows.pitch).round()
    };
    assert_eq!(first_row_after(12.0), 2.0, "a 12 pt mark takes one row");
    assert!(first_row_after(36.0) >= 4.0, "a 36 pt mark takes rows 1 to 3: {}", first_row_after(36.0));
}

#[test]
fn an_empty_paragraphs_mark_box_is_scaled_vertically() {
    // A 12 pt mark at 300% vertical scale has a 36 pt em box, as a glyph of that style has, so it
    // takes the rows a 36 pt mark takes.
    let (lines, rows) = grid_lines("AB\n\nCD", aligned(R::EmCenter), |d, sid| {
        d.story_mut(sid).unwrap().format_chars(3..4, |f| {
            f.over.v_scale = Some(3.0);
            f.over.leading = Some(designcraft_doc::Leading::Points(6.0));
        });
    });
    let after = ((em_box(lines.last().unwrap()).0 - rows.top) / rows.pitch).round();
    assert!(after >= 4.0, "a 36 pt high mark takes rows 1 to 3: {after}");
}

#[test]
fn vertical_justification_moves_frame_grid_lines_by_whole_rows() {
    // InDesign: Bottom puts the last line on the last row and Center moves the lines by whole rows.
    for vj in [designcraft_doc::VerticalJustification::Bottom, designcraft_doc::VerticalJustification::Center] {
        let (lines, rows) = grid_lines("AB\nCD\nEF", aligned(R::EmCenter), |d, sid| {
            let fid = d.story(sid).unwrap().frames[0];
            d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = vj;
        });
        for l in &lines {
            let at = (em_box(l).0 - rows.top) / rows.pitch;
            assert!((at - at.round()).abs() < 1e-6, "{vj:?}: a line between rows ({at})");
        }
        let last = (em_box(lines.last().unwrap()).0 - rows.top) / rows.pitch;
        assert!(last.round() > 2.0, "{vj:?}: the lines moved ({last})");
        if vj == designcraft_doc::VerticalJustification::Bottom {
            let next = rows.top + (last.round() + 1.0) * rows.pitch + rows.cell;
            assert!(next > 400.0 + 1e-6, "{vj:?}: a row is left below the last line ({last})");
        }
    }
}

#[test]
fn vertical_justification_uses_the_frame_grid_over_a_baseline_grid() {
    // A caller may give a frame both grids. Lines are placed on the frame grid's rows, so
    // justification moves them by its rows, not by the baseline grid's 10 pt steps.
    let (mut d, sid, fid) = doc_with("AB\nCD\nEF", Rect::new(0.0, 0.0, 300.0, 400.0), aligned(R::EmCenter));
    d.story_mut(sid).unwrap().frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
    if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
        tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        tf.options.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
    }
    let mut specs = frame_specs(&d, sid);
    let rows = specs[0].frame_grid.expect("a frame grid frame has rows");
    specs[0].grid = Some((rows.top, 10.0));
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    let lines: Vec<&Line> = all_lines(&cs);
    for l in &lines {
        let at = (em_box(l).0 - rows.top) / rows.pitch;
        assert!((at - at.round()).abs() < 1e-6, "a line between rows ({at})");
    }
    let last = (em_box(lines.last().unwrap()).0 - rows.top) / rows.pitch;
    assert!(rows.top + (last.round() + 1.0) * rows.pitch + rows.cell > 400.0 + 1e-6, "a row is left below the last line ({last})");
}

/// The row the first of `lines` one-line paragraphs sits on, in a frame grid of 12 pt cells 18 pt
/// apart whose rows run `extent` pt, justified `vj`.
fn justified_first_row(extent: f64, lines: usize, vj: designcraft_doc::VerticalJustification) -> i64 {
    let text = vec!["AB"; lines].join("\n");
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, extent), aligned(R::EmCenter));
    d.story_mut(sid).unwrap().frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
    tf.options.vertical_justification = vj;
    let rows = frame_specs(&d, sid)[0].frame_grid.expect("a frame grid frame has rows");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let at = (em_box(all_lines(&cs)[0]).0 - rows.top) / rows.pitch;
    assert!((at - at.round()).abs() < 1e-6, "a line between rows ({at})");
    at.round() as i64
}

/// Frame extent, lines, and the first line's row with Center and with Bottom, as measured in
/// InDesign 20.4.1: 300 pt holds 17 rows and 282 pt holds 16.
const JUSTIFIED_ROWS: [(f64, usize, i64, i64); 4] = [(300.0, 2, 7, 15), (300.0, 3, 7, 14), (282.0, 2, 7, 14), (282.0, 3, 6, 13)];

#[test]
fn an_empty_paragraph_sits_where_a_character_typed_in_it_does() {
    // The rows' roman baseline and ICF come from the face: an empty paragraph takes its mark's
    // face, so typing a character there doesn't move the line.
    for r in [R::Baseline, R::IcfTop, R::IcfBottom, R::EmCenter] {
        let second = |text: &str| grid_lines(text, aligned(r), |_, _| {}).0[1].baseline;
        assert!(close(second("AB\n\nCD"), second("AB\nX\nCD")), "{r:?}: empty {} typed {}", second("AB\n\nCD"), second("AB\nX\nCD"));
    }
}

#[test]
fn justify_keeps_the_first_and_last_lines_on_rows_and_spreads_the_rest() {
    // Measured in InDesign 20.4.1 (horizontal frames; vertical ones have no rows here yet): in
    // 16 rows, 3 lines go on row 0, halfway between rows 7 and 8, and on row 15; 4 lines in 5 rows
    // go 24 pt apart, off the 18 pt rows.
    let tops = |extent: f64, lines: usize| {
        let text = vec!["AB"; lines].join("\n");
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, extent), aligned(R::EmCenter));
        d.story_mut(sid).unwrap().frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
        let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
        tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        tf.options.vertical_justification = designcraft_doc::VerticalJustification::Justify;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| em_box(l).0).collect::<Vec<f64>>()
    };
    for (extent, lines, expected) in [(282.0, 3, vec![0.0, 135.0, 270.0]), (84.0, 4, vec![0.0, 24.0, 48.0, 72.0]), (300.0, 2, vec![0.0, 288.0])] {
        let got = tops(extent, lines);
        assert!(got.len() == expected.len() && got.iter().zip(&expected).all(|(a, b)| close(*a, *b)), "{extent} pt, {lines} lines: {got:?}");
    }
}

#[test]
fn every_column_under_a_spanning_paragraph_starts_on_the_row_after_its_rows() {
    // A heading across both columns takes rows 0 to 2 (gyoudori 3). The text under it starts on
    // row 3 in the first column and in the second.
    let text = format!("HEAD\n{}", ["AB"; 8].join("\n"));
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 120.0), aligned(R::EmCenter));
    let st = d.story_mut(sid).unwrap();
    st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
    st.format_paras(0..4, |p| {
        p.para.span_columns = Some(designcraft_doc::SpanColumns::Span(0));
        p.para.grid_gyoudori = Some(3);
    });
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
    tf.options.columns = 2;
    let rows = frame_specs(&d, sid)[0].frame_grid.expect("a frame grid frame has rows");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let at: Vec<f64> = lines.iter().map(|l| (em_box(l).0 - rows.top) / rows.pitch).collect();
    assert_eq!(lines.len(), 9, "{at:?}");
    assert!(close(at[1], 3.0) && close(at[5], 3.0), "the columns start on row 3: {at:?}");
}

#[test]
fn every_sub_column_after_a_heading_starts_on_the_row_after_its_rows() {
    // A heading takes rows 0 to 2 (gyoudori 3); the paragraphs after it are set in two split
    // columns. The second sub-column starts where the first does, not inside the heading's rows.
    let text = format!("HEAD\n{}", ["AB"; 8].join("\n"));
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 120.0), aligned(R::EmTop));
    let st = d.story_mut(sid).unwrap();
    st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
    st.format_paras(0..4, |p| p.para.grid_gyoudori = Some(3));
    for p in &mut st.paras[1..] {
        p.para.span_columns = Some(designcraft_doc::SpanColumns::Split(2));
    }
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
    let rows = frame_specs(&d, sid)[0].frame_grid.expect("a frame grid frame has rows");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let at: Vec<(f64, f64)> = lines.iter().map(|l| (((em_box(l).0 - rows.top) / rows.pitch).round(), l.x0)).collect();
    let second = at.iter().position(|(_, x)| *x > at[1].1 + 1.0).expect("the text reaches the second sub-column");
    assert!(at[1].0 >= 3.0, "the first sub-column starts after the heading's rows: {at:?}");
    assert_eq!(at[second].0, at[1].0, "the second sub-column starts on the same row: {at:?}");
}

#[test]
fn a_paragraph_gyoudori_block_measures_an_empty_last_line_as_a_typed_one() {
    // A block of two lines whose last is empty (a forced line break before the paragraph end) is
    // centred like the block with a character typed on that line: both measure the last line
    // from an em box of the same face and size.
    let first = |text: &str| {
        let para = ParaAttrs { grid_gyoudori: Some(4), paragraph_gyoudori: Some(true), ..aligned(R::EmCenter) };
        let (lines, rows) = grid_lines(text, para, |_, _| {});
        (em_box(&lines[0]).0 - rows.top) / rows.pitch
    };
    let (empty, typed) = (first("AB\u{2028}\nEF"), first("AB\u{2028}X\nEF"));
    assert!(close(empty, typed), "empty {empty} typed {typed}");
}

#[test]
fn centre_leaves_the_odd_row_after_the_lines() {
    use designcraft_doc::VerticalJustification::{Bottom, Center};
    for (extent, lines, centre, bottom) in JUSTIFIED_ROWS {
        assert_eq!(justified_first_row(extent, lines, Center), centre, "Center, {extent} pt, {lines} lines");
        assert_eq!(justified_first_row(extent, lines, Bottom), bottom, "Bottom, {extent} pt, {lines} lines");
    }
}

#[test]
fn bottom_keeps_the_descenders_of_lines_off_the_rows_inside_the_frame() {
    // In 300 pt the last of the 17 rows ends on the frame's edge. Lines on the rows end on it,
    // their descenders below the frame (InDesign, observed). A last paragraph with no grid
    // alignment moves as in a plain frame, where they stay inside: also under a paragraph that is
    // on the rows, where the lines move by whole rows (in 296 pt a row more would put them out).
    let last_ink = |extent: f64, first: ParaAttrs, last: ParaAttrs| {
        let (mut d, sid, fid) = doc_with("AB\nCD", Rect::new(0.0, 0.0, 400.0, extent), first);
        let st = d.story_mut(sid).unwrap();
        st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
        st.paras[1].para = last;
        let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
        tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        tf.options.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = *all_lines(&cs).last().unwrap();
        l.baseline + l.descent
    };
    let (on, off) = (aligned(R::EmCenter), ParaAttrs::default());
    let (both_on, both_off) = (last_ink(300.0, on.clone(), on.clone()), last_ink(300.0, off.clone(), off.clone()));
    assert!(both_on > 300.0 + 1e-6, "on the rows: {both_on}");
    assert!(both_off <= 300.0 + 1e-6, "off the rows: {both_off}");
    let last_off = last_ink(296.0, on, off);
    assert!(last_off <= 296.0 + 1e-6, "the last line off the rows: {last_off}");
}

#[test]
fn space_before_moves_a_line_to_the_next_row_it_reaches() {
    // Space before 20 takes the next line past row 1 to row 2; 5 keeps it on row 1.
    for (space, row) in [(5.0, 1.0), (20.0, 2.0)] {
        let (lines, rows) = grid_lines("AB\nCD", aligned(R::EmTop), |d, sid| {
            let st = d.story_mut(sid).unwrap();
            // Leading as solid as the cell, as Apply Grid Format leaves it (100 % auto leading).
            st.format_chars(0..5, |f| f.over.leading = Some(designcraft_doc::Leading::Points(12.0)));
            st.format_paras(3..5, |p| p.para.space_before = Some(space));
        });
        assert!(close(em_box(&lines[1]).0, rows.top + row * rows.pitch), "{space}: {:?}", em_box(&lines[1]));
    }
}

#[test]
fn paragraphs_not_aligned_to_the_grid_follow_their_leading() {
    let (lines, rows) = grid_lines("AB\nCD", ParaAttrs::default(), |_, _| {});
    let step = lines[1].baseline - lines[0].baseline;
    assert!(!close(step, rows.pitch), "no snapping: {step}");
}

#[test]
fn a_frame_grid_replaces_the_baseline_grid() {
    let (lines, rows) = grid_lines("AB\nCD", aligned(R::Baseline), |d, sid| {
        d.settings.baseline_grid.start = 3.0;
        d.settings.baseline_grid.increment = 10.0;
        let fid = d.story(sid).unwrap().frames[0];
        if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
            tf.options.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(0.0, 10.0));
        }
    });
    // On the rows (18 apart), not on the 10 pt baseline grids.
    assert!(close(lines[1].baseline - lines[0].baseline, rows.pitch), "{} {}", lines[0].baseline, lines[1].baseline);
}

#[test]
fn hostile_grids_compose_without_panicking() {
    for g in [
        FrameGrid { size: f64::NAN, line_aki: f64::INFINITY, ..Default::default() },
        FrameGrid { size: 0.0, line_aki: -1e9, v_scale: 0.0, ..Default::default() },
        FrameGrid { size: 1e12, h_scale: f64::NEG_INFINITY, ..Default::default() },
    ] {
        let (mut d, sid, _) = doc_with("AB\nCD", Rect::new(0.0, 0.0, 300.0, 400.0), aligned(R::EmCenter));
        d.story_mut(sid).unwrap().frame_grid = Some(g);
        let rows = frame_specs(&d, sid)[0].frame_grid.unwrap();
        assert!(rows.pitch > 0.0 && rows.cell > 0.0, "{rows:?}");
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(all_lines(&cs).iter().all(|l| l.baseline.is_finite()));
    }
}

/// Grid tracking (InDesign, observed black-box with 12 pt cells and a 2 pt character aki): each
/// full-width character's em grows by the aki, so 12 pt text advances 14 and lands on the cells;
/// Latin keeps its width, and the mojikumi aki grows with the em.
mod grid_tracking {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};

    use super::*;

    const FAMILY: &str = "Grid Tracking Test";

    /// The glyphs of one-line `text` at 12 pt in a frame `width` wide: a frame grid of 12 pt cells
    /// and a 2 pt aki when `grid`, with grid tracking `on` and the paragraph's mojikumi `set`.
    fn line(text: &str, width: f64, grid: bool, on: bool, set: &str, vertical: bool) -> Vec<Vec<PlacedGlyph>> {
        line_in(text, Rect::new(0.0, 0.0, width, 400.0), grid, on, set, vertical)
    }

    /// [`line`] in frame `rect`.
    fn line_in(text: &str, rect: Rect, grid: bool, on: bool, set: &str, vertical: bool) -> Vec<Vec<PlacedGlyph>> {
        line_with(text, rect, grid, on, set, vertical, |_| {})
    }

    /// [`line_in`] after `edit` of the story.
    fn line_with(text: &str, rect: Rect, grid: bool, on: bool, set: &str, vertical: bool, edit: impl FnOnce(&mut Story)) -> Vec<Vec<PlacedGlyph>> {
        // ◌́ is a mark without an advance, in its base's cluster.
        let glyphs = [
            ('漢', '‰'),
            ('字', '‰'),
            ('（', '‰'),
            ('A', 'A'),
            ('１', '‰'),
            ('２', '‰'),
            ('1', '1'),
            ('2', '2'),
            ('\u{301}', '\u{301}'),
            ('※', '‰'),
            ('…', '‰'),
            ('→', '‰'),
            ('—', '‰'),
        ];
        let font = designcraft_fonts::testing::font_mapping(FAMILY, &glyphs).unwrap();
        designcraft_fonts::FontDb::global().add_font(font);
        let para = ParaAttrs { cjk_grid_tracking: Some(on), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, rect, para);
        let st = d.story_mut(sid).unwrap();
        st.vertical = vertical;
        st.frame_grid = grid.then(|| FrameGrid { size: 12.0, char_aki: 2.0, ..Default::default() });
        st.paras[0].para.mojikumi = Some(set.into());
        st.format_chars(0..text.len(), |f| {
            f.over.font_family = Some(FAMILY.into());
            f.over.size = Some(12.0);
        });
        // A custom set whose brackets take a negative aki before an ideograph.
        Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
            name: "Closed Up".into(),
            based_on: "LineEndAllOneHalfEmEnum".into(),
            overrides: vec![MojikumiAki {
                target_class: 27,
                side_class: 12,
                after: true,
                minimum: -0.75,
                desired: -0.75,
                maximum: -0.75,
                ..Default::default()
            }],
        });
        edit(d.story_mut(sid).unwrap());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.glyphs.clone()).collect()
    }

    fn xs(glyphs: &[PlacedGlyph]) -> Vec<f64> {
        glyphs.iter().filter(|g| g.adv > 0.0).map(|g| g.x).collect()
    }

    fn advance(glyphs: &[PlacedGlyph], c: char) -> f64 {
        glyphs.iter().find(|g| g.rendered_char == c).map(|g| g.adv).unwrap()
    }

    #[test]
    fn full_width_characters_advance_by_the_cell_and_start_on_the_first() {
        for vertical in [false, true] {
            let on = line("漢字漢字", 300.0, true, true, "Nothing", vertical);
            let off = line("漢字漢字", 300.0, true, false, "Nothing", vertical);
            let (on, off) = (xs(&on[0]), xs(&off[0]));
            let em = off[1] - off[0];
            assert!(close(on[0], off[0]), "the first glyph stays on the line start: {on:?} {off:?}");
            for w in on.windows(2) {
                assert!(close(w[1] - w[0], em + 2.0 * em / 12.0), "vertical {vertical}: {on:?}");
            }
        }
    }

    #[test]
    fn only_a_frame_grid_tracks() {
        let plain = line("漢字漢字", 300.0, false, true, "Nothing", false);
        let off = line("漢字漢字", 300.0, true, false, "Nothing", false);
        assert_eq!(xs(&plain[0]), xs(&off[0]));
    }

    #[test]
    fn latin_keeps_its_width_and_the_mojikumi_aki_grows_with_the_em() {
        // Kana–Latin aki: 3 pt at 12 pt, 3.5 pt with a 2 pt grid aki (InDesign).
        let set = "LineEndAllOneHalfEmEnum";
        let on = &line("漢A漢", 300.0, true, true, set, false)[0];
        let off = &line("漢A漢", 300.0, true, false, set, false)[0];
        assert!(close(advance(on, 'A'), advance(off, 'A')), "Latin keeps its width");
        // The kanji before the Latin: grown by the aki's share of its width, less the half it gives
        // back at the line start, plus the grown kana–Latin aki.
        let (glyph, em) = (advance(&line("漢", 300.0, true, false, set, false)[0], '漢'), 12.0);
        let aki = advance(off, '漢') - glyph;
        let grown = glyph * 14.0 / 12.0 - glyph * 2.0 / em / 2.0 + aki * 14.0 / 12.0;
        assert!(close(advance(on, '漢'), grown), "{} {grown}", advance(on, '漢'));
        // A half-width opening bracket at the line start grows by half the aki.
        let on = &line("（漢", 300.0, true, true, set, false)[0];
        let off = &line("（漢", 300.0, true, false, set, false)[0];
        assert!(advance(off, '（') < 0.75 * advance(off, '漢'), "the set halves it at the line start");
        // Grown with the em, less half of its own growth given back at the line start.
        let (half, grown) = (advance(off, '（'), advance(off, '（') * 14.0 / 12.0);
        assert!(close(advance(on, '（'), grown - (grown - half) / 2.0), "{} {half}", advance(on, '（'));
    }

    #[test]
    fn a_frame_as_wide_as_its_cells_holds_that_many_characters() {
        // Vertical, where the test font's glyphs advance a whole em, as the grid's cells do.
        let em = {
            let off = line("漢字", 300.0, true, false, "Nothing", true);
            xs(&off[0])[1] - xs(&off[0])[0]
        };
        let pitch = em + 2.0 * em / 12.0;
        // Five cells and the four aki between them: seven characters set five on the first line.
        let width = 5.0 * pitch - 2.0 * em / 12.0;
        let lines = line_in("漢字漢字漢字漢", Rect::new(0.0, 0.0, 400.0, width), true, true, "Nothing", true);
        assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [5, 2]);
    }

    /// Tracking and the paragraph's letter spacing are room between characters: the character
    /// grows by its share of the aki whatever follows it (noted in review).
    #[test]
    fn tracking_and_letter_spacing_do_not_grow_with_the_character() {
        let wide = Rect::new(0.0, 0.0, 300.0, 400.0);
        let pitch = |on: bool, edit: fn(&mut Story)| {
            let l = line_with("漢字漢字", wide, true, on, "Nothing", false, edit);
            let x = xs(&l[0]);
            x[2] - x[1]
        };
        let grown = |edit: fn(&mut Story)| pitch(true, edit) - pitch(false, edit);
        let plain = grown(|_| {});
        let tracked = |st: &mut Story| st.format_chars(0..12, |f| f.over.tracking = Some(100.0));
        let spaced = |st: &mut Story| st.format_paras(0..12, |p| p.para.letter_space_desired = Some(0.5));
        assert!(pitch(false, tracked) > pitch(false, |_| {}) && pitch(false, spaced) > pitch(false, |_| {}), "the spacing is set");
        assert!(close(grown(tracked), plain), "tracking: {} {plain}", grown(tracked));
        assert!(close(grown(spaced), plain), "letter spacing: {} {plain}", grown(spaced));
    }

    /// A tate-chu-yoko group is one character (InDesign, observed black-box with 12, １２, 1 and 123
    /// in 100 pt cells and a 20 pt aki): the character after it is where it is after a kanji in the
    /// group's place, and the group's glyphs keep one place along the line (noted in review).
    #[test]
    fn a_tate_chu_yoko_group_is_tracked_as_one_character() {
        let tall = Rect::new(0.0, 0.0, 400.0, 300.0);
        let after = |gs: &[PlacedGlyph]| gs.iter().rfind(|g| g.rendered_char == '字').map(|g| g.x).unwrap();
        // A kanji in the group's place: where the next character is, and how far tracking moves it.
        let place = |on: bool| line_in("漢漢字漢", tall, true, on, "Nothing", true).remove(0);
        let kanji = after(&place(true));
        let kanji_moved = xs(&place(true))[1] - xs(&place(false))[1];
        for digits in ["１２", "12"] {
            let text = format!("漢{digits}字漢");
            let group = |st: &mut Story| st.format_chars(3..3 + digits.len(), |f| f.over.tate_chu_yoko = Some(true));
            let along = |on: bool| {
                let glyphs = line_with(&text, tall, true, on, "Nothing", true, group).remove(0);
                (glyphs.iter().filter_map(|g| g.tcy.map(|t| g.x + t[0])).collect::<Vec<f64>>(), after(&glyphs))
            };
            let ((on, next), (off, _)) = (along(true), along(false));
            assert!(on.len() == 2 && close(on[0], on[1]), "{digits}: the digits are at {on:?}");
            assert!(close(next, kanji), "{digits}: the next character is at {next}, after a kanji at {kanji}");
            assert!(close(on[0] - off[0], kanji_moved), "{digits}: the group moved {}, a kanji {kanji_moved}", on[0] - off[0]);
        }
    }

    /// The symbols a Japanese face sets full-width are tracked as ideographs are, and the dash
    /// U+2014 is left as Latin is (InDesign, observed black-box in both directions with ※ … ① ★ ○
    /// → Ⅱ, the dash, half-width kana and A between kanji).
    #[test]
    fn full_width_symbols_are_tracked_and_the_dash_is_not() {
        for vertical in [false, true] {
            // How far grid tracking moves the character after `c`.
            let moved = |c: char| {
                let next = |on: bool| {
                    line(&format!("漢{c}字漢"), 300.0, true, on, "Nothing", vertical)[0]
                        .iter()
                        .find(|g| g.rendered_char == '字')
                        .map(|g| g.x)
                        .unwrap()
                };
                next(true) - next(false)
            };
            let (kanji, latin) = (moved('漢'), moved('A'));
            assert!(kanji > latin + 0.01, "vertical {vertical}: {kanji} {latin}");
            for c in ['※', '…', '→'] {
                // As a kanji where the stand-in glyph is as wide as one: turned in a vertical line
                // it is wider, and takes more.
                let ok = if vertical { moved(c) > kanji - 0.01 } else { close(moved(c), kanji) };
                assert!(ok, "vertical {vertical}, {c}: {} after it, {kanji} after a kanji", moved(c));
            }
            assert!(close(moved('—'), latin), "vertical {vertical}: {} after the dash, {latin} after A", moved('—'));
        }
    }

    /// A group closes up by a negative aki as a kanji in its place does, with negative letter
    /// spacing too: the bound that keeps an advance forwards is the group's advance, not one of
    /// its glyphs', which share the em.
    #[test]
    fn a_tate_chu_yoko_group_closes_up_as_one_character() {
        let tall = Rect::new(0.0, 0.0, 400.0, 300.0);
        // How far grid tracking moves the character after the second one.
        let moved = |text: &str, group: Option<std::ops::Range<usize>>| {
            let next = |on: bool| {
                let l = line_with(text, tall, true, on, "Nothing", true, |st| {
                    st.frame_grid = Some(FrameGrid { size: 12.0, char_aki: -2.0, ..Default::default() });
                    st.format_paras(0..text.len(), |p| p.para.letter_space_desired = Some(-0.5));
                    if let Some(group) = group.clone() {
                        st.format_chars(group, |f| f.over.tate_chu_yoko = Some(true));
                    }
                });
                l[0].iter().rfind(|g| g.rendered_char == '字').map(|g| g.x).unwrap()
            };
            next(true) - next(false)
        };
        let kanji = moved("漢漢字漢", None);
        assert!(kanji < 0.0, "the cells close up: {kanji}");
        for digits in ["１２", "12"] {
            let group = moved(&format!("漢{digits}字漢"), Some(3..3 + digits.len()));
            assert!(close(group, kanji), "{digits}: after the group {group}, after a kanji {kanji}");
        }
        // The group's glyphs share what it closes up by: with an aki larger than one's share of
        // the em, none goes backwards.
        let l = line_with("漢121字漢", tall, true, true, "Nothing", true, |st| {
            st.frame_grid = Some(FrameGrid { size: 12.0, char_aki: -6.0, ..Default::default() });
            st.format_chars(3..6, |f| f.over.tate_chu_yoko = Some(true));
        });
        let group: Vec<f64> = l[0].iter().filter(|g| g.tcy.is_some()).map(|g| g.adv).collect();
        assert!(group.len() == 3 && group.iter().all(|a| *a > 0.0), "{group:?}");
        // Glyphs of two sizes keep unequal advances under letter spacing: each gives up its own
        // share (noted in review).
        let l = line_with("漢12字漢", tall, true, true, "Nothing", true, |st| {
            st.frame_grid = Some(FrameGrid { size: 12.0, char_aki: -8.0, ..Default::default() });
            st.format_paras(0..11, |p| p.para.letter_space_desired = Some(-0.5));
            st.format_chars(3..5, |f| f.over.tate_chu_yoko = Some(true));
            st.format_chars(4..5, |f| f.over.size = Some(6.0));
        });
        let group: Vec<f64> = l[0].iter().filter(|g| g.tcy.is_some()).map(|g| g.adv).collect();
        assert!(group.len() == 2 && group.iter().all(|a| *a > 0.0), "{group:?}");
    }

    /// A line's last character gives its half back with a mark after it too: the mark ends the
    /// cluster, and without the half there it went to a line of its own (noted in review).
    #[test]
    fn a_mark_after_the_last_character_stays_on_its_line() {
        let em = {
            let off = line("漢字", 300.0, true, false, "Nothing", true);
            xs(&off[0])[1] - xs(&off[0])[0]
        };
        // Five cells and the four aki between them.
        let width = 5.0 * (em + 2.0 * em / 12.0) - 2.0 * em / 12.0;
        let lines = |text: &str| line_in(text, Rect::new(0.0, 0.0, 400.0, width), true, true, "Nothing", true);
        assert_eq!(lines("漢字漢字漢").len(), 1);
        let marked = lines("漢字漢字漢\u{301}");
        assert_eq!(marked.len(), 1, "{:?}", marked.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(marked[0].iter().filter(|g| g.adv > 0.0).count(), 5);
    }

    /// The room is the character's, so a mark on it stays where it is on its base, with tracking
    /// after the cluster (which the mark's advance carries) or without (noted in review).
    #[test]
    fn a_mark_keeps_its_place_on_a_tracked_character() {
        let wide = Rect::new(0.0, 0.0, 300.0, 400.0);
        for (vertical, tracking) in [(false, 0.0), (true, 0.0), (false, 100.0), (true, 100.0)] {
            let on_base = |on: bool| {
                let l = line_with("漢字\u{301}漢", wide, true, on, "Nothing", vertical, |st| {
                    st.format_chars(0..11, |f| f.over.tracking = Some(tracking))
                })
                .remove(0);
                // The base and its mark are the glyphs of the second character's cluster.
                let cluster: Vec<&PlacedGlyph> = l.iter().filter(|g| g.byte == 3).collect();
                assert_eq!(cluster.len(), 2);
                cluster[1].x - cluster[0].x
            };
            assert!(close(on_base(true), on_base(false)), "vertical {vertical}, tracking {tracking}: {} {}", on_base(true), on_base(false));
        }
    }

    /// A mark has no width of its own, so it gives nothing back at a line's edges: a line starts
    /// where it does without the mark, whatever spacing the paragraph has (noted in review).
    #[test]
    fn a_mark_gives_nothing_back_at_a_line_edge() {
        let wide = Rect::new(0.0, 0.0, 300.0, 400.0);
        let first = |text: &str| {
            let l = line_with(text, wide, true, true, "Nothing", true, |st| st.format_paras(0..3, |p| p.para.letter_space_desired = Some(-0.5)))
                .remove(0);
            l[0].x
        };
        assert!(close(first("漢\u{301}字漢"), first("漢字漢")), "{} {}", first("漢\u{301}字漢"), first("漢字漢"));
    }

    /// A mark that a line break parts from its base starts its line where it does without grid
    /// tracking: it does not keep the half it moved back by on its base (noted in review).
    #[test]
    fn a_mark_parted_from_its_base_starts_its_line() {
        let em = {
            let off = line("漢字", 300.0, true, false, "Nothing", true);
            xs(&off[0])[1] - xs(&off[0])[0]
        };
        for marks in ["\u{301}", "\u{301}\u{301}"] {
            // The marks that start the second line, tracked or not.
            let starts = |on: bool| {
                // Five characters to a line.
                let pitch = if on { em + 2.0 * em / 12.0 } else { em };
                let lines =
                    line_in(&format!("漢字漢字漢{marks}字漢字漢字"), Rect::new(0.0, 0.0, 400.0, 5.0 * pitch + 0.5), true, on, "Nothing", true);
                lines[1].iter().take_while(|g| g.byte == 12).map(|g| g.x).collect::<Vec<f64>>()
            };
            let (on, off) = (starts(true), starts(false));
            assert_eq!((on.len(), off.len()), (marks.len() / 2, marks.len() / 2), "the marks start the second line");
            assert!(on.iter().zip(&off).all(|(a, b)| close(*a, *b)), "{on:?} {off:?}");
        }
    }

    /// A negative aki closes the cells up and never turns a character backwards, however little
    /// negative tracking has left of its advance (noted in review).
    #[test]
    fn a_negative_aki_leaves_a_tightly_tracked_line_running_forwards() {
        let l = line_with("漢字漢字", Rect::new(0.0, 0.0, 300.0, 400.0), true, true, "Nothing", true, |st| {
            st.frame_grid = Some(FrameGrid { size: 12.0, char_aki: -2.0, ..Default::default() });
            st.format_chars(0..12, |f| f.over.tracking = Some(-900.0));
        });
        let x = xs(&l[0]);
        assert!(x.windows(2).all(|w| w[1] > w[0]), "{x:?}");
        // With marks, whose advance carries the tracking after their cluster.
        let l = line_with("漢\u{301}字\u{301}漢\u{301}字", Rect::new(0.0, 0.0, 300.0, 400.0), true, true, "Nothing", true, |st| {
            st.frame_grid = Some(FrameGrid { size: 12.0, char_aki: -2.0, ..Default::default() });
            st.format_chars(0..18, |f| f.over.tracking = Some(-900.0));
        });
        let bases: Vec<f64> = l[0].iter().filter(|g| g.rendered_char == '漢' || g.rendered_char == '字').map(|g| g.x).collect::<Vec<_>>();
        let bases: Vec<f64> = bases.chunks(2).map(|c| c[0]).collect();
        assert!(bases.len() == 4 && bases.windows(2).all(|w| w[1] > w[0]), "{bases:?}");
    }

    /// What a character gives back at the line start is its own width's: a negative mojikumi aki
    /// after it takes nothing from that width, tracked or not (noted in review).
    #[test]
    fn a_negative_aki_after_a_character_does_not_move_it_at_the_line_start() {
        let first = |set: &str| {
            let tracked = |st: &mut Story| st.format_chars(0..6, |f| f.over.tracking = Some(500.0));
            line_with("（漢", Rect::new(0.0, 0.0, 300.0, 400.0), true, true, set, true, tracked)[0][0].x
        };
        let (closed, plain) = (first("MojikumiTable/Closed Up"), first("LineEndAllOneHalfEmEnum"));
        assert!(close(closed, plain), "{closed} {plain}");
    }

    /// The last character of a paragraph gives back half its aki too: a frame as wide as the cells
    /// and the aki between them holds the whole paragraph on one line (noted in review).
    #[test]
    fn the_last_line_ends_on_its_last_cell() {
        let xs = xs(&line("漢字", 300.0, true, false, "Nothing", true)[0]);
        let (em, aki) = (xs[1] - xs[0], 2.0 * (xs[1] - xs[0]) / 12.0);
        let lines = |width: f64| line_in("漢字漢字漢", Rect::new(0.0, 0.0, 400.0, width), true, true, "Nothing", true).len();
        let width = 5.0 * em + 4.0 * aki;
        assert_eq!((lines(width), lines(width - aki / 4.0)), (1, 2));
    }
}
