use super::*;

// ---------------------------------------------------------------------------------------------
// Editing and moving markers (Parts A and B).
// ---------------------------------------------------------------------------------------------

// (Part A/B tests go here.)

// ---------------------------------------------------------------------------------------------
// Reading markers (Part C).
// ---------------------------------------------------------------------------------------------

/// A story of `text`. The reading-order test labels each endnote character with the letter after it.
fn labelled_text(text: &str) -> Story {
    Story::with_text(StoryId(0), text, crate::ParaFormat::default())
}

#[test]
fn reading_order_walks_cells_where_their_table_is_anchored() {
    use crate::endnotes::ENDNOTE_REF;
    use crate::table::{CellRange, Table};
    let e = ENDNOTE_REF;

    // Row 0: a cell with `p`, and a cell with `q`, a nested table holding `n`, then `r`.
    // Row 1: one cell merged across both columns, holding `m`.
    let mut nested = Table::new(2, 1, 1, 0, 0, 50.0);
    nested.cell_mut(0, 0).unwrap().text = labelled_text(&format!("{e}n"));
    let mut table = Table::new(3, 2, 2, 0, 0, 200.0);
    table.cell_mut(0, 0).unwrap().text = labelled_text(&format!("{e}p"));
    let mut q = labelled_text(&format!("{e}q{e}r"));
    q.insert_table(e.len_utf8() + 1, nested);
    table.cell_mut(0, 1).unwrap().text = q;
    table.merge(CellRange::new(1, 0, 1, 1)).unwrap();
    table.cell_mut(1, 0).unwrap().text = labelled_text(&format!("{e}m"));

    let mut host = labelled_text(&format!("{e}a\n{e}z"));
    host.insert_table(e.len_utf8() + 1, table);

    let found = host.points_in_reading_order::<EndnoteKind>();
    let label = |p: &PointPath| {
        let st = host.cell_story(&p.cells).expect("the path resolves");
        assert!(st.text[p.pos..].starts_with(e), "the position is an endnote character");
        assert_eq!(st.text[..p.pos].matches(e).count(), p.index, "the index counts the endnotes before it");
        st.text[p.pos + e.len_utf8()..].chars().next().unwrap()
    };
    let labels: String = found.iter().map(label).collect();
    assert_eq!(labels, "apqnrmz", "host text, cells in row-major order with the nested table inside its cell, host text");

    let path = |l: char| &found[labels.find(l).unwrap()].cells;
    assert!(path('a').is_empty() && path('z').is_empty());
    assert!(path('n').len() > path('q').len() && path('n').starts_with(path('q')), "the nested cell's path goes through its cell");
}

#[test]
fn attr_spans_merge_equal_runs_and_split_where_a_value_changes() {
    use crate::ChangeMark;
    let mut st = labelled_text("aaaabbbbccccddddeeee");
    let (style_split, change_at, cond_at, plain_at) = (4, 8, 12, 16);
    st.format_chars(0..cond_at, |f| f.over.conditions = Some(vec!["A".into()]));
    st.format_chars(cond_at..plain_at, |f| f.over.conditions = Some(vec!["B".into()]));
    st.format_chars(change_at..cond_at, |f| f.over.change = Some(ChangeMark::Inserted));
    // Two runs that differ only in something else: one span over both.
    st.format_chars(0..style_split, |f| f.style = "Emphasis".into());
    assert!(st.runs().any(|(r, _)| r.end == style_split), "the style splits the runs");

    let spans: Vec<_> = st.attr_spans(0..st.len()).collect();
    let starts: Vec<usize> = spans.iter().map(|s| s.range.start).collect();
    assert_eq!(starts, [0, change_at, cond_at], "one span across the style split, new spans where the change or conditions differ");
    assert!(spans.windows(2).all(|w| w[0].range.end == w[1].range.start));
    assert!(spans.iter().all(|s| s.range.end <= plain_at), "text with no conditions and no change gives no span");
}
