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
    heading_in(false, size, r)
}

/// [`heading`] in a horizontal or a vertical story.
fn heading_in(vertical: bool, size: f64, r: R) -> (Vec<Line>, FrameRows) {
    let big = move |d: &mut Document, sid: StoryId| {
        let st = d.story_mut(sid).unwrap();
        st.vertical = vertical;
        st.format_chars(0..4, |f| f.over.size = Some(size));
    };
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
fn justified_first_row(vertical: bool, extent: f64, lines: usize, vj: designcraft_doc::VerticalJustification) -> i64 {
    let text = vec!["AB"; lines].join("\n");
    let rect = if vertical { Rect::new(0.0, 0.0, extent, 400.0) } else { Rect::new(0.0, 0.0, 400.0, extent) };
    let (mut d, sid, fid) = doc_with(&text, rect, aligned(R::EmCenter));
    let st = d.story_mut(sid).unwrap();
    st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
    st.vertical = vertical;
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
    // Measured in InDesign 20.4.1 (horizontal frames here; the vertical test follows): in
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
        assert_eq!(justified_first_row(false, extent, lines, Center), centre, "Center, {extent} pt, {lines} lines");
        assert_eq!(justified_first_row(false, extent, lines, Bottom), bottom, "Bottom, {extent} pt, {lines} lines");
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

/// Vertical frame grids: the same rules in the turned box the composer sets vertical text in,
/// where the frame's right edge is the top and rows follow leftwards.
mod vertical {
    use super::*;

    fn upright(d: &mut Document, sid: StoryId) {
        d.story_mut(sid).unwrap().vertical = true;
    }

    #[test]
    fn rows_start_at_the_right_edge_and_are_as_wide_as_a_cell_across() {
        let (mut d, sid, _) = doc_with("AB", Rect::new(0.0, 0.0, 300.0, 400.0), aligned(R::EmCenter));
        // 10 pt cells at 80 % wide and 120 % high: horizontal rows are 12 high, vertical ones 8 wide.
        d.story_mut(sid).unwrap().frame_grid = Some(FrameGrid { size: 10.0, h_scale: 0.8, v_scale: 1.2, line_aki: 6.0, ..Default::default() });
        let across = |d: &Document| frame_specs(d, sid)[0].frame_grid.map(|r| (r.top, r.cell, r.pitch));
        assert_eq!(across(&d), Some((0.0, 12.0, 18.0)));
        upright(&mut d, sid);
        // The turned box starts at the frame's right edge (its top); the text area here has no inset.
        assert_eq!(across(&d), Some((0.0, 8.0, 14.0)));
        assert!(frame_specs(&d, sid)[0].grid.is_none(), "no baseline grid in a frame grid");
    }

    #[test]
    fn lines_go_on_the_rows_as_in_horizontal_text() {
        for r in [R::EmTop, R::EmCenter, R::EmBottom, R::IcfTop, R::IcfBottom, R::Baseline] {
            let (across, _) = grid_lines("AB\nCD\nEF", aligned(r), |_, _| {});
            let (down, rows) = grid_lines("AB\nCD\nEF", aligned(r), upright);
            assert_eq!(down.len(), 3);
            let boxes = |ls: &[Line]| ls.iter().map(em_box).collect::<Vec<_>>();
            let (a, b) = (boxes(&across), boxes(&down));
            for (k, (h, v)) in a.iter().zip(&b).enumerate() {
                assert!(close(h.0, v.0) && close(h.1, v.1), "{r:?} line {k}: {a:?} {b:?}");
            }
            assert!(close(b[1].0 - b[0].0, rows.pitch), "{r:?}: {b:?}");
        }
    }

    #[test]
    fn a_heading_takes_the_rows_from_the_right_as_indesign_sets_it() {
        // InDesign, 20 pt in 12 pt cells with a 6 pt line aki, from the frame's right edge:
        // Em Box Center 5..25, Em Box Top 0..20, Em Box Bottom 10..30.
        for (r, from) in [(R::EmCenter, 5.0), (R::EmTop, 0.0), (R::EmBottom, 10.0)] {
            let (lines, rows) = heading_in(true, 20.0, r);
            let (right, left) = em_box(&lines[0]);
            assert!(close(right, rows.top + from) && close(left, rows.top + from + 20.0), "{r:?}: {right}..{left}");
        }
        // Roman baseline: on the second row's roman baseline, as in horizontal text.
        let (lines, rows) = heading_in(true, 20.0, R::Baseline);
        let (top, bottom) = em_box(&lines[0]);
        let roman = (lines[0].baseline - top) / (bottom - top);
        assert!(close(lines[0].baseline, rows.top + rows.pitch + roman * rows.cell), "{}", lines[0].baseline);
    }

    #[test]
    fn a_frame_as_wide_as_its_rows_holds_a_line_on_every_row() {
        // 17 rows of 12 pt cells 18 pt apart are 300 pt: the last row ends at the frame's edge. The
        // face's descender passes that edge, and the line still goes on the row, as a horizontal
        // frame 300 pt high takes it.
        let text = ["AB"; 30].join("\n");
        let count = |vertical: bool| {
            let rect = if vertical { Rect::new(0.0, 0.0, 300.0, 400.0) } else { Rect::new(0.0, 0.0, 400.0, 300.0) };
            let (mut d, sid, fid) = doc_with(&text, rect, aligned(R::EmCenter));
            let st = d.story_mut(sid).unwrap();
            st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
            st.vertical = vertical;
            d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            all_lines(&cs).len()
        };
        assert_eq!((count(false), count(true)), (17, 17));
    }

    #[test]
    fn an_empty_paragraph_takes_its_marks_rows_as_in_horizontal_text() {
        let row_after = |vertical: bool, mark: f64| {
            let (lines, rows) = grid_lines("AB\n\nCD", aligned(R::EmCenter), |d, sid| {
                let st = d.story_mut(sid).unwrap();
                st.vertical = vertical;
                st.format_chars(3..4, |f| {
                    f.over.size = Some(mark);
                    f.over.leading = Some(designcraft_doc::Leading::Points(6.0));
                });
            });
            ((em_box(lines.last().unwrap()).0 - rows.top) / rows.pitch).round()
        };
        for mark in [12.0, 36.0] {
            assert_eq!(row_after(true, mark), row_after(false, mark), "{mark} pt mark");
        }
        assert!(row_after(true, 36.0) >= 4.0, "a 36 pt mark takes rows 1 to 3: {}", row_after(true, 36.0));
    }

    #[test]
    fn vertical_justification_moves_lines_by_whole_rows() {
        // The turned box is as deep as the frame is wide (300), so Bottom is the frame's left edge.
        for vj in [designcraft_doc::VerticalJustification::Bottom, designcraft_doc::VerticalJustification::Center] {
            let (lines, rows) = grid_lines("AB\nCD\nEF", aligned(R::EmCenter), |d, sid| {
                upright(d, sid);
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
                assert!(next > 300.0 + 1e-6, "{vj:?}: a row is left beyond the last line ({last})");
            }
        }
    }

    #[test]
    fn centre_and_bottom_take_the_rows_horizontal_text_takes() {
        // Measured in InDesign 20.4.1: the rows are the same in both directions, and Bottom reaches
        // the row that ends at the frame's left edge.
        use designcraft_doc::VerticalJustification::{Bottom, Center};
        for (extent, lines, centre, bottom) in JUSTIFIED_ROWS {
            assert_eq!(justified_first_row(true, extent, lines, Center), centre, "Center, {extent} pt, {lines} lines");
            assert_eq!(justified_first_row(true, extent, lines, Bottom), bottom, "Bottom, {extent} pt, {lines} lines");
        }
    }

    #[test]
    fn an_empty_paragraph_sits_where_a_character_typed_in_it_does() {
        for r in [R::Baseline, R::IcfTop, R::IcfBottom, R::EmCenter] {
            let second = |text: &str| grid_lines(text, aligned(r), upright).0[1].baseline;
            assert!(close(second("AB\n\nCD"), second("AB\nX\nCD")), "{r:?}: empty {} typed {}", second("AB\n\nCD"), second("AB\nX\nCD"));
        }
    }

    #[test]
    fn justify_spreads_the_lines_between_the_first_and_last_rows() {
        // Measured in InDesign 20.4.1 with the horizontal case: the first line on the row at the
        // frame's right edge, the last on the row at its left edge, the rest evenly between, off
        // the rows.
        for (extent, lines, expected) in [(282.0, 3, vec![0.0, 135.0, 270.0]), (84.0, 4, vec![0.0, 24.0, 48.0, 72.0]), (300.0, 2, vec![0.0, 288.0])] {
            let text = vec!["AB"; lines].join("\n");
            let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, extent, 400.0), aligned(R::EmCenter));
            let st = d.story_mut(sid).unwrap();
            st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
            st.vertical = true;
            let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
            tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
            tf.options.vertical_justification = designcraft_doc::VerticalJustification::Justify;
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let got: Vec<f64> = all_lines(&cs).iter().map(|l| em_box(l).0).collect();
            assert!(got.len() == expected.len() && got.iter().zip(&expected).all(|(a, b)| close(*a, *b)), "{extent} pt, {lines} lines: {got:?}");
        }
    }

    #[test]
    fn every_column_under_a_spanning_paragraph_starts_on_the_row_after_its_rows() {
        // Columns of a vertical frame are stacked from the top; a heading across both takes rows 0
        // to 2 from the right edge, and the text starts on row 3 in each.
        let text = format!("HEAD\n{}", ["AB"; 8].join("\n"));
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 120.0, 300.0), aligned(R::EmCenter));
        let st = d.story_mut(sid).unwrap();
        st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
        st.vertical = true;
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

    /// A vertical frame grid story of 12 pt cells 18 pt apart whose rows run `extent` pt, after `edit`.
    fn composed(text: &str, extent: f64, vj: designcraft_doc::VerticalJustification, edit: impl FnOnce(&mut Document, StoryId)) -> Vec<Line> {
        let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, extent, 400.0), aligned(R::EmCenter));
        let st = d.story_mut(sid).unwrap();
        st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
        st.vertical = true;
        let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
        tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        tf.options.vertical_justification = vj;
        edit(&mut d, sid);
        all_lines(&compose_story(&d, sid, &ComposeOptions::default())).into_iter().cloned().collect()
    }

    /// Justification holds a line by what it was fitted with: an empty paragraph by its mark's em
    /// box, so it reaches the row a typed one does (noted in review).
    #[test]
    fn an_empty_last_paragraph_is_justified_as_a_typed_one() {
        use designcraft_doc::VerticalJustification::{Bottom, Center};
        for vj in [Bottom, Center] {
            for extent in (280..=320).step_by(2).map(f64::from) {
                let first = |text: &str| composed(text, extent, vj, |_, _| {})[0].baseline;
                assert!(close(first("AB\n"), first("AB\nX")), "{vj:?}, {extent} pt: empty {} typed {}", first("AB\n"), first("AB\nX"));
            }
        }
    }

    /// The em box a line is justified by is the one its row was chosen by, its largest character's:
    /// with faces of different units per em the largest glyph scale is another glyph's, and the
    /// line went a row too far (noted in review).
    #[test]
    fn a_justified_line_of_two_faces_keeps_its_em_box_in_the_frame() {
        for extent in (560..=640).map(|e| f64::from(e) / 2.0) {
            let lines = composed("AB\nCD", extent, designcraft_doc::VerticalJustification::Bottom, |d, sid| {
                let st = d.story_mut(sid).unwrap();
                st.format_chars(3..4, |f| {
                    f.over.font_family = Some("Inter".into());
                    f.over.size = Some(20.0);
                });
                st.format_chars(4..5, |f| f.over.font_family = Some("Source Sans 3".into()));
            });
            // The larger character's em box, by its size in points.
            let l = lines.last().unwrap();
            let em_of = |g: &PlacedGlyph| g.face.units_per_em() * g.sy.abs();
            let g = l.glyphs.iter().max_by(|a, b| em_of(a).total_cmp(&em_of(b))).unwrap();
            let (asc, desc) = g.face.vertical_metrics();
            let top = g.face.ideographic_em_box().map_or(em_of(g) * asc / (asc + desc), |e| e.0 / g.face.units_per_em() * em_of(g));
            let left = l.baseline + g.y - top + em_of(g);
            assert!(left <= extent + EPS, "{extent} pt: the em box ends at {left}");
        }
    }

    /// A line beside an object is in segments on one row, and each is fitted by its em box: the
    /// last row holds the segment after the object as it holds the one before it (noted in review).
    #[test]
    fn a_line_beside_an_object_takes_the_last_row_on_both_sides() {
        let text = ["AB"; 400].join(" ");
        let lines = |wrap: bool| {
            composed(&text, 300.0, designcraft_doc::VerticalJustification::Top, |d, _| {
                if wrap {
                    // Over the last rows (the frame's left edge), halfway along the lines.
                    let (id, lid) = (ItemId(d.alloc()), d.default_layer());
                    let path = designcraft_geom::shapes::rectangle(Rect::new(-10.0, 180.0, 60.0, 220.0));
                    let mut it = designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Rectangle, path);
                    it.wrap.mode = WrapMode::BoundingBox;
                    it.wrap.side = WrapSide::BothSides;
                    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
                }
            })
        };
        let (plain, wrapped) = (lines(false), lines(true));
        let last = plain.last().unwrap().baseline;
        let on_last: Vec<&Line> = wrapped.iter().filter(|l| close(l.baseline, last)).collect();
        assert_eq!(on_last.len(), 2, "segments on the last row, of {} lines", wrapped.len());
        assert!(on_last[0].x1 < on_last[1].x0, "one on each side of the object");
    }

    /// Above footnotes a justified line keeps its descenders clear, as when it was fitted: a
    /// column's first line is fitted without its own note's room, so its em box is no measure of
    /// where it may go (noted in review).
    #[test]
    fn a_justified_line_stays_clear_of_its_columns_footnotes() {
        for extent in (240..=330).step_by(3).map(f64::from) {
            let (mut d, sid, fid) = doc_with("AB", Rect::new(0.0, 0.0, extent, 400.0), aligned(R::EmCenter));
            d.footnote_options.space_before = 20.0;
            let st = d.story_mut(sid).unwrap();
            st.frame_grid = Some(FrameGrid { size: 12.0, line_aki: 6.0, ..Default::default() });
            st.vertical = true;
            st.insert_note(1, "Synthetic footnote.", ParaFormat::default());
            let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
            tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
            tf.options.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let ft = cs.frame(fid).unwrap();
            assert_eq!(ft.notes.len(), 1, "{extent} pt");
            let limit = ft.notes[0].rect.y0 - d.footnote_options.space_before;
            let l = ft.lines.last().unwrap();
            assert!(l.baseline + l.descent <= limit + 0.01, "{extent} pt: the line reaches {} past {limit}", l.baseline + l.descent);
        }
    }

    /// An upright character lies across its line by its width, so text in the grid's own format
    /// takes one row a line whatever its scales, with its box on the row (found in a read of the
    /// code: it was measured by its height, and took two rows at 80 % by 120 %).
    #[test]
    fn upright_text_scaled_as_the_grid_takes_one_row_a_line() {
        for (h, v) in [(0.8, 1.2), (1.2, 0.8)] {
            // The roman baseline of the character's own em box is outside the box across the line;
            // the box is on the row all the same (noted in review).
            for (r, at) in [(R::EmTop, 0.0), (R::EmCenter, 0.5), (R::EmBottom, 1.0), (R::Baseline, 0.5)] {
                let (mut d, sid, fid) = doc_with("漢字\n漢字\n漢字", Rect::new(0.0, 0.0, 300.0, 300.0), aligned(r));
                let st = d.story_mut(sid).unwrap();
                st.frame_grid = Some(FrameGrid { size: 10.0, h_scale: h, v_scale: v, line_aki: 6.0, ..Default::default() });
                st.vertical = true;
                let n = st.text.len();
                st.format_chars(0..n, |f| {
                    f.over.size = Some(10.0);
                    f.over.h_scale = Some(h);
                    f.over.v_scale = Some(v);
                });
                d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
                let rows = frame_specs(&d, sid)[0].frame_grid.expect("a frame grid frame has rows");
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                let centres: Vec<f64> = all_lines(&cs).iter().map(|l| em_centre_of(l)).collect();
                assert_eq!(centres.len(), 3);
                for (k, c) in centres.iter().enumerate() {
                    // The character is a cell wide across the line, about its em box's centre.
                    let edge = c - rows.cell / 2.0 + at * rows.cell;
                    let want = rows.top + k as f64 * rows.pitch + at * rows.cell;
                    assert!(close(edge, want), "{h} by {v}, {r:?}, line {k}: {edge} not {want}");
                }
            }
        }
    }

    /// An empty paragraph's mark is upright like the characters typed there: scaled as the grid,
    /// it takes the rows and the place a character does (noted in review; in InDesign 2027 too an
    /// empty paragraph takes the rows a typed one does at 80 % by 120 % and 120 % by 80 %).
    #[test]
    fn an_empty_paragraph_scaled_as_the_grid_takes_the_rows_a_character_does() {
        for r in [R::EmTop, R::EmCenter, R::EmBottom, R::Baseline, R::IcfTop, R::IcfBottom] {
            let lines = |text: &str| {
                let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), aligned(r));
                let st = d.story_mut(sid).unwrap();
                st.frame_grid = Some(FrameGrid { size: 10.0, h_scale: 0.8, v_scale: 1.2, line_aki: 6.0, ..Default::default() });
                st.vertical = true;
                let n = st.text.len();
                st.format_chars(0..n, |f| {
                    f.over.size = Some(10.0);
                    f.over.h_scale = Some(0.8);
                    f.over.v_scale = Some(1.2);
                });
                d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<f64>>()
            };
            let (empty, typed) = (lines("漢字\n\n漢字"), lines("漢字\n漢\n漢字"));
            assert!(empty.len() == 3 && empty.iter().zip(&typed).all(|(a, b)| close(*a, *b)), "{r:?}: empty {empty:?} typed {typed:?}");
        }
    }

    /// A line of upright and turned characters takes the same rows whichever comes last (as
    /// measured in InDesign 2027).
    #[test]
    fn a_line_of_upright_and_turned_characters_takes_its_rows_whatever_their_order() {
        for r in [R::EmTop, R::EmCenter, R::EmBottom] {
            let lines = |text: &str| {
                let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), aligned(r));
                let st = d.story_mut(sid).unwrap();
                st.frame_grid = Some(FrameGrid { size: 10.0, h_scale: 0.8, v_scale: 1.2, line_aki: 6.0, ..Default::default() });
                st.vertical = true;
                let n = st.text.len();
                st.format_chars(0..n, |f| {
                    f.over.size = Some(10.0);
                    f.over.h_scale = Some(0.8);
                    f.over.v_scale = Some(1.2);
                });
                d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                all_lines(&cs).iter().map(|l| em_centre_of(l)).collect::<Vec<f64>>()
            };
            let (first, last) = (lines("漢A\n漢A\n漢A"), lines("A漢\nA漢\nA漢"));
            assert!(first.len() == 3 && first.iter().zip(&last).all(|(a, b)| close(*a, *b)), "{r:?}: 漢A {first:?}, A漢 {last:?}");
        }
    }
    /// Of several characters of one size the widest across the line is the one it is measured by,
    /// wherever it stands: a narrower upright character after a turned one took its place, and
    /// the line a row fewer (noted in review).
    #[test]
    fn a_mixed_line_is_measured_by_its_widest_character_wherever_it_stands() {
        for r in [R::EmTop, R::EmCenter, R::EmBottom] {
            let lines = |wide: std::ops::Range<usize>, narrow: std::ops::Range<usize>| {
                let (mut d, sid, fid) = doc_with("漢A漢\n漢A漢\n漢A漢", Rect::new(0.0, 0.0, 300.0, 300.0), aligned(r));
                let st = d.story_mut(sid).unwrap();
                st.frame_grid = Some(FrameGrid { size: 10.0, h_scale: 0.8, v_scale: 1.2, line_aki: 6.0, ..Default::default() });
                st.vertical = true;
                let n = st.text.len();
                st.format_chars(0..n, |f| {
                    f.over.size = Some(10.0);
                    f.over.v_scale = Some(1.2);
                });
                // Each line is 8 bytes with its break: two ideographs of 3 bytes around a letter.
                for line in 0..3 {
                    st.format_chars(line * 8 + wide.start..line * 8 + wide.end, |f| f.over.h_scale = Some(1.6));
                    st.format_chars(line * 8 + narrow.start..line * 8 + narrow.end, |f| f.over.h_scale = Some(0.8));
                }
                d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<f64>>()
            };
            let (first, last) = (lines(0..3, 4..7), lines(4..7, 0..3));
            assert!(first.len() == 3 && first.iter().zip(&last).all(|(a, b)| close(*a, *b)), "{r:?}: wide first {first:?}, wide last {last:?}");
        }
    }

    /// An upright character of a face without an ideographic em box fills the face's em box, and
    /// so does the mark of an empty paragraph there: it was placed by the face's ascender and
    /// descender, off the place of a character typed in it. Without Rotate Roman the character is
    /// turned and keeps those proportions, and so does the mark (noted in review).
    #[test]
    fn an_empty_paragraph_of_roman_text_sits_where_a_character_typed_in_it_does() {
        for (r, rotate) in [R::EmTop, R::EmCenter, R::EmBottom].into_iter().flat_map(|r| [(r, true), (r, false)]) {
            let second = |text: &str| {
                let lines = grid_lines(text, ParaAttrs { rotate_roman: Some(rotate), ..aligned(r) }, |d, sid| {
                    upright(d, sid);
                    let st = d.story_mut(sid).unwrap();
                    let n = st.text.len();
                    st.format_chars(0..n, |f| f.over.font_family = Some("Inter".into()));
                });
                lines.0[1].baseline
            };
            assert!(
                close(second("AB\n\nCD"), second("AB\nX\nCD")),
                "{r:?}, Rotate Roman {rotate}: empty {} typed {}",
                second("AB\n\nCD"),
                second("AB\nX\nCD")
            );
        }
    }

    /// An upright character wider than it is tall reaches further across its row than its face's
    /// descender: a justified line keeps that box in the frame (noted in review).
    #[test]
    fn a_justified_line_of_wide_upright_characters_keeps_its_box_in_the_frame() {
        for extent in (560..=640).map(|e| f64::from(e) / 2.0) {
            let lines = composed("漢字\n漢字", extent, designcraft_doc::VerticalJustification::Bottom, |d, sid| {
                let st = d.story_mut(sid).unwrap();
                let n = st.text.len();
                st.format_chars(0..n, |f| {
                    f.over.size = Some(10.0);
                    f.over.h_scale = Some(1.2);
                    f.over.v_scale = Some(0.8);
                });
            });
            // The character is 12 pt wide across the line, about the middle of its em box.
            let left = em_centre_of(lines.last().unwrap()) + 6.0;
            assert!(left <= extent + EPS, "{extent} pt: the box ends at {left}");
        }
    }
}
