//! Tables through craft-objects.

use craft_objects::model as co;
use craft_objects::{Limits, bundle};
use designcraft_color::Color;
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{CellRange, CellStroke, Document, ParaFormat, RowKind, SpreadRef, Table, TextDirection};
use designcraft_geom::Rect;
use std::sync::Arc;

use super::read::Reader;
use super::table::{table_in, table_out};
use super::write::Writer;

fn swatch(name: &str, color: Color) -> Swatch {
    Swatch {
        name: name.into(),
        value: SwatchValue::Color { color, color_type: designcraft_color::ColorType::Process },
        locked: false,
        named: true,
        hidden: false,
    }
}

/// A header row over two body rows of three columns: the first two body rows' first two cells
/// merged, holding "Bold plain" with "Bold" bold; the header's first cell filled with Sky at half
/// tint; the last column's first body cell with a 3 pt Brand Red top edge and a 0.5 pt bottom one.
fn table(rtl: bool) -> Table {
    let mut t = Table::new(7, 2, 3, 1, 0, 300.0);
    if rtl {
        t.options.direction = TextDirection::RightToLeft;
    }
    t.merge(CellRange::new(1, 0, 2, 1)).unwrap();
    let owner = t.cell_mut(1, 0).unwrap();
    owner.text.insert(0, "Bold plain");
    owner.text.format_chars(0..4, |f| f.over.font_style = Some("Bold".into()));
    let head = t.cell_mut(0, 0).unwrap();
    (head.fill, head.fill_tint) = ("Sky".into(), 0.5);
    let edged = t.cell_mut(1, 2).unwrap();
    edged.strokes[0] = CellStroke { weight: 3.0, color: "Brand Red".into(), ..Default::default() };
    edged.strokes[2] = CellStroke { weight: 0.5, ..Default::default() };
    for side in [0, 2] {
        edged.border_overrides[side] = true;
        edged.stroke_defined[side] = true;
    }
    t
}

/// The strokes drawn along one side of a cell, as (weight, swatch).
fn side(t: &Table, cell: (usize, usize), side: usize) -> Vec<(f64, String)> {
    let owners = t.owners();
    designcraft_compose::table::cell_side_strokes(t, &owners, cell, side).iter().map(|s| (s.stroke.weight, s.stroke.color.clone())).collect()
}

#[test]
fn a_table_round_trips_with_merges_header_edges_fill_and_run_formatting() {
    for rtl in [false, true] {
        let mut d = Document::new(&NewDocument::default());
        d.swatches.push(swatch("Brand Red", Color::rgb(0.875, 0.125, 0.25)));
        d.swatches.push(swatch("Sky", Color::rgb(0.25, 0.5, 1.0)));
        let layer = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 436.0, 436.0), layer, "", ParaFormat::default()).unwrap();
        d.story_mut(sid).unwrap().insert_table(0, table(rtl));
        let source = d.story(sid).unwrap().tables[&7].clone();

        let cache = designcraft_compose::Cache::new();
        let generator = co::Generator { app: "DesignCraft".into(), version: "test".into() };
        let mut w = Writer::new(&d, &cache, generator);
        let (written, lost) = table_out(&mut w, sid, &source);
        assert!(!lost, "nothing in this table is outside the format (rtl {rtl})");
        let node = w.node(co::NodeKind::Table(written));
        w.payload.nodes.push(node);
        let bytes = bundle::encode(&w.payload).expect("encodes");
        let decoded = bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes");

        let mut r = Reader::new(Document::new(&NewDocument::default()), &decoded.payload, decoded.report.clone());
        let co::NodeKind::Table(pasted) = &decoded.payload.nodes[0].kind else { panic!("a table node") };
        let t = table_in(&mut r, pasted, 9).expect("reads");
        assert!(r.report.is_empty(), "nothing is lost: {:?}", r.report.dropped());
        t.check().unwrap();

        assert_eq!(t.options.direction, source.options.direction);
        assert_eq!(t.rows.iter().map(|r| r.kind).collect::<Vec<_>>(), [RowKind::Header, RowKind::Body, RowKind::Body]);
        let merged = t.cell(1, 0).unwrap();
        assert_eq!((merged.row_span, merged.col_span), (2, 2), "the merged cell keeps its spans (rtl {rtl})");
        assert_eq!(t.owner(2, 1), (1, 0));

        let head = t.cell(0, 0).unwrap();
        assert_eq!(head.fill, "Sky");
        assert!((head.fill_tint - 0.5).abs() < 1e-6, "tint {}", head.fill_tint);
        assert!(!t.cell(0, 1).unwrap().has_fill());

        let top = side(&t, (1, 2), 0);
        let bottom = side(&t, (1, 2), 2);
        assert_eq!(top, side(&source, (1, 2), 0), "top edge (rtl {rtl})");
        assert_eq!(bottom, side(&source, (1, 2), 2), "bottom edge (rtl {rtl})");
        assert_eq!(top, [(3.0, "Brand Red".to_string())]);
        assert!(bottom[0].0 < top[0].0, "the edges keep their two weights");
        // The neighbours above and below draw the same edges.
        assert_eq!(side(&t, (0, 2), 2), top);
        assert_eq!(side(&t, (2, 2), 0), bottom);
        for name in ["Brand Red", "Sky"] {
            assert_eq!(r.doc.resolve_color(name, 1.0), d.resolve_color(name, 1.0), "{name} keeps its colour");
        }

        let text = &merged.text;
        assert_eq!(text.text, "Bold plain");
        let styles: Vec<Option<&str>> = text.chars.iter().map(|c| c.format.over.font_style.as_deref()).collect();
        assert_eq!(text.chars.first().map(|c| c.len), Some(4), "the bold run is the first word: {styles:?}");
        assert_eq!(styles.first(), Some(&Some("Bold")));
        assert!(styles.len() >= 2 && styles[1] != Some("Bold"), "the second run is not bold: {styles:?}");
    }
}

/// Every node of `nodes` and of their groups.
fn walk<'a>(nodes: &'a [co::Node], out: &mut Vec<&'a co::Node>) {
    for n in nodes {
        out.push(n);
        if let co::NodeKind::Group(g) = &n.kind {
            walk(&g.children, out);
        }
    }
}

#[test]
fn a_copied_text_frame_writes_its_table_in_the_text_flow_and_outlines_it() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(swatch("Brand Red", Color::rgb(0.875, 0.125, 0.25)));
    d.swatches.push(swatch("Sky", Color::rgb(0.25, 0.5, 1.0)));
    let layer = d.default_layer();
    let before = "Before the table.\n";
    let (_, sid) = d
        .add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 436.0, 436.0), layer, "Before the table.\nAfter the table.", ParaFormat::default())
        .unwrap();
    d.story_mut(sid).unwrap().insert_table(before.len(), table(false));
    let snap = crate::clipboard::ClipSnapshot { doc: Arc::new(d), origin: 0.0 };
    let payload = super::to_objects(&snap, &designcraft_compose::Cache::new());
    let bytes = bundle::encode(&payload).expect("encodes");
    let p = bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes").payload;

    let story = p.stories.iter().find(|s| !s.frames.is_empty()).expect("the frame's story");
    assert_eq!(story.text.split('\n').collect::<Vec<_>>(), ["Before the table.", co::Paragraph::TABLE_TEXT, "After the table."]);
    assert!(story.paragraphs[0].table.is_none() && story.paragraphs[2].table.is_none());
    let id = story.paragraphs[1].table.expect("the table's paragraph names it");
    let node = p.inline_tables.iter().find(|n| n.id == id).expect("an inline table");
    assert!(node.transform.is_none());
    let co::NodeKind::Table(t) = &node.kind else { panic!("a table node") };
    assert_eq!((t.rows.len(), t.columns.len()), (3, 3));
    assert_eq!(t.rows.iter().map(|r| r.header).collect::<Vec<_>>(), [true, false, false]);
    let merged = t.cell(1, 0).unwrap();
    assert_eq!((merged.row_span.get(), merged.col_span.get()), (2, 2));
    assert!(t.cell(2, 1).unwrap().covered);
    let cell_text = &p.stories[merged.story.expect("the merged cell's text").0 as usize];
    assert_eq!(cell_text.text, "Bold plain");
    assert!(cell_text.runs.len() >= 2, "the bold word keeps its own run");
    let format = |r: usize, c: usize| t.cell(r, c).and_then(|c| c.format).map(|f| &t.formats[f.0 as usize]);
    assert!(format(0, 0).is_some_and(|f| !f.fills.is_empty()), "the header cell's fill");
    let top = |r, c| format(r, c).and_then(|f| f.borders.top.as_ref()).map_or(0.0, |s| s.width);
    assert!(top(1, 2) > top(1, 1), "the heavier top edge stays on its cell");

    // Readers without tables draw the frame's fallback: the table's fill, edges and cell text.
    let mut all = Vec::new();
    walk(&p.nodes, &mut all);
    let text = all.iter().find(|n| matches!(n.kind, co::NodeKind::Text(_))).expect("the text node");
    let Some(co::Fallback::Nodes(fallback)) = &text.fallback else { panic!("an outline fallback") };
    let mut drawn = Vec::new();
    walk(fallback, &mut drawn);
    let paths: Vec<&co::Path> = drawn.iter().filter_map(|n| if let co::NodeKind::Path(p) = &n.kind { Some(p) } else { None }).collect();
    let tinted = |p: &&co::Path| p.fills.iter().any(|f| matches!(f, co::Paint::Solid(s) if s.tint.is_some()));
    assert!(paths.iter().any(tinted), "the header cell's tinted fill");
    assert!(paths.iter().any(|p| !p.strokes.is_empty() && p.fills.is_empty()), "the edges");
    let glyphs = paths.iter().filter(|p| !p.fills.is_empty() && p.strokes.is_empty() && !tinted(p)).count();
    assert!(glyphs > 2, "the cell text is outlined beside the story's two lines ({glyphs} glyph paths)");
}
