//! Tables through craft-objects.

use craft_objects::model as co;
use craft_objects::{Limits, bundle};
use designcraft_color::Color;
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{CellRange, CellStroke, Document, ParaFormat, RowKind, SpreadRef, Table, TextDirection};
use designcraft_geom::Rect;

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
