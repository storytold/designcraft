//! Tables through craft-objects.

use craft_objects::model as co;
use craft_objects::{Limits, bundle, fixtures};
use designcraft_color::Color;
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Align, CellRange, CellStroke, Document, ItemId, ParaFormat, RowKind, SpreadRef, Story, TABLE_ANCHOR, Table, TextDirection};
use designcraft_geom::Rect;
use serde_json::json;

use super::read::Reader;
use super::table::{table_in, table_out};
use super::write::Writer;
use super::{from_objects, text_from_objects};
use crate::clipboard::ClipSnapshot;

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

/// The craft-libs sample, pasted as objects.
fn sample_clipping() -> (ClipSnapshot, co::Report) {
    let bytes = bundle::encode(&fixtures::vector()).expect("encodes");
    from_objects(bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes")).expect("converts")
}

/// The text of a table's cells that have some, in grid order.
fn cell_text(t: &Table) -> Vec<&str> {
    t.cells.iter().map(|c| c.text.text.as_str()).filter(|s| !s.is_empty()).collect()
}

/// The sample's 3 x 3 price table (merged header and body cells, right to left).
fn is_price_table(t: &Table) -> bool {
    let mut text = cell_text(t);
    text.sort_unstable();
    (t.nrows(), t.ncols()) == (3, 3)
        && text == ["2.50", "Item", "Price", "Tea"]
        && (0..3).any(|c| t.cell(0, c).is_some_and(|x| x.col_span == 2))
        && (0..3).any(|c| t.cell(1, c).is_some_and(|x| x.row_span == 2))
}

/// The placed table becomes a frame of its size holding only the table, the inline one stays in
/// its story's flow with its paragraph's placement, and the cells' paragraph style comes along with
/// its character settings.
#[test]
fn the_sample_payloads_tables_paste_as_tables() {
    let (snap, report) = sample_clipping();
    assert!(!report.dropped().contains(&co::Feature::Table), "{:?}", report.dropped());
    let d = &snap.doc;
    let frames: Vec<(_, &Story)> = d.spreads[0].items.iter().filter_map(|it| Some((it, d.story(it.text_frame()?.story)?))).collect();

    let (frame, st) = frames.iter().find(|(_, st)| st.text == TABLE_ANCHOR.to_string()).expect("a frame holding only the placed table");
    st.check().unwrap();
    assert_eq!((st.paras.len(), st.frames.as_slice()), (1, [frame.id].as_slice()));
    let t = st.para_table(0).expect("its paragraph holds the table");
    assert!(is_price_table(t), "{:?}", cell_text(t));
    let size = frame.path.bounds().unwrap();
    let width: f64 = t.columns.iter().map(|c| c.width).sum();
    let height: f64 = t.rows.iter().map(|r| r.height).sum();
    assert!((size.width() - width).abs() < 1e-6 && (size.height() - height).abs() < 1e-6, "the frame is the table's size: {size:?}");
    let placed = fixtures::vector().nodes.iter().find(|n| matches!(n.kind, co::NodeKind::Table(_))).and_then(|n| n.transform).unwrap();
    assert_eq!(frame.xf, placed, "the frame sits where the table node was");
    let head = t.cells.iter().find(|c| c.text.text == "Item").unwrap();
    assert_eq!(head.text.paras[0].style, "Table Head");
    let style = d.styles.para("Table Head").expect("the cells' paragraph style comes along");
    assert!(style.chars.size.is_some() && style.chars.fill.is_some(), "with its character settings: {:?}", style.chars);

    let (_, st) = frames.iter().find(|(_, st)| st.text.starts_with("Before the table.")).expect("the story with the inline table");
    st.check().unwrap();
    assert_eq!(st.text, format!("Before the table.\n{TABLE_ANCHOR}\nAfter the table."));
    let t = st.para_table(1).expect("the middle paragraph holds the table");
    assert_eq!((t.nrows(), t.ncols(), cell_text(t)), (1, 2, vec!["Size", "A4"]));
    let (placement, _) = d.styles.resolve_para(&st.paras[1]);
    assert_eq!(placement.align, Align::Center);
    assert!(placement.left_indent > 0.0 && placement.space_before > 0.0, "{placement:?}");
    assert_eq!(st.tables.len(), 1);
}

/// With an insertion point the sample's tables paste into the story there, the placed one in a
/// paragraph of its own; without one the placed table pastes as a new frame holding it.
#[test]
fn a_pasted_table_arrives_at_the_caret_or_in_a_new_frame() {
    let mut s = crate::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "XY"})).unwrap()["id"].as_u64().unwrap();
    let sid = s.doc().unwrap().doc.item(ItemId(id)).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 1, "focus": 1})).unwrap();
    s.text_clipboard = text_from_objects(&fixtures::vector_decoded());
    s.execute("edit.paste", &json!({})).unwrap();
    let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
    st.check().unwrap();
    let paras: Vec<&str> = st.text.split('\n').collect();
    assert_eq!((paras.first(), paras.last()), (Some(&"XPoint text"), Some(&"Y")), "{paras:?}");
    let placed = paras.len() - 2;
    assert_eq!(paras[placed], TABLE_ANCHOR.to_string());
    assert!(st.para_table(placed).is_some_and(|t| is_price_table(t)));
    assert_eq!(st.tables.len(), 2, "the inline table comes too");

    s.execute("edit.deselectAll", &json!({})).unwrap();
    assert!(s.doc().unwrap().selection.text.is_none());
    s.clipboard = Some(sample_clipping().0);
    s.text_clipboard = None;
    let ids = s.execute("edit.paste", &json!({})).unwrap()["ids"].clone();
    let d = &s.doc().unwrap().doc;
    let holds_table = |id: &serde_json::Value| {
        let story = d.item(ItemId(id.as_u64().unwrap())).and_then(|it| d.story(it.text_frame()?.story));
        story.is_some_and(|st| st.text == TABLE_ANCHOR.to_string() && st.para_table(0).is_some_and(|t| is_price_table(t)))
    };
    assert_eq!(ids.as_array().unwrap().iter().filter(|id| holds_table(id)).count(), 1, "one new frame holds the table");
}
