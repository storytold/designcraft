//! Tables through craft-objects.

use craft_objects::model as co;
use craft_objects::{Limits, bundle, fixtures};
use designcraft_color::Color;
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{
    Align, CellRange, CellStroke, Document, ItemId, ParaFormat, RowKind, SpreadRef, Story, StrokeType, TABLE_ANCHOR, Table, TextDirection,
};
use designcraft_geom::Rect;
use serde_json::json;
use std::sync::Arc;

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
        let bytes = bundle::encode(&w.payload, &Limits::DEFAULT).expect("encodes");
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

#[test]
fn a_cell_gradient_keeps_its_angle_through_copy_and_paste() {
    use designcraft_color::{Gradient, GradientKind, GradientStop};
    let mut d = Document::new(&NewDocument::default());
    let fade = Gradient {
        kind: GradientKind::Linear,
        stops: vec![GradientStop::new(0.0, Color::rgb(1.0, 0.0, 0.0)), GradientStop::new(1.0, Color::rgb(0.0, 0.0, 1.0))],
    };
    d.swatches.push(Swatch { name: "Fade".into(), value: SwatchValue::Gradient { gradient: fade }, locked: false, named: true, hidden: false });
    let layer = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 436.0, 436.0), layer, "", ParaFormat::default()).unwrap();
    let mut source = Table::new(7, 2, 2, 0, 0, 300.0);
    let cell = source.cell_mut(0, 0).unwrap();
    (cell.fill, cell.gradient_angle) = ("Fade".into(), Some(90.0));
    d.story_mut(sid).unwrap().insert_table(0, source.clone());

    let cache = designcraft_compose::Cache::new();
    let mut w = Writer::new(&d, &cache, co::Generator { app: "DesignCraft".into(), version: "test".into() });
    let (written, _) = table_out(&mut w, sid, &source);
    let node = w.node(co::NodeKind::Table(written));
    w.payload.nodes.push(node);
    let decoded = bundle::decode(&bundle::encode(&w.payload, &Limits::DEFAULT).expect("encodes"), &Limits::DEFAULT).expect("decodes");
    let mut r = Reader::new(Document::new(&NewDocument::default()), &decoded.payload, decoded.report.clone());
    let co::NodeKind::Table(pasted) = &decoded.payload.nodes[0].kind else { panic!("a table node") };
    let t = table_in(&mut r, pasted, 9).expect("reads");
    assert!(!r.report.dropped().contains(&co::Feature::Gradient), "{:?}", r.report.dropped());
    let angle = t.cell(0, 0).unwrap().gradient_angle;
    assert!(angle.is_some_and(|a| (a - 90.0).abs() < 1e-6), "the pasted cell keeps its angle: {angle:?}");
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
    let snap = crate::clipboard::ClipSnapshot { doc: Arc::new(d), origin: 0.0, source: None, copy: None };
    let payload = super::to_objects(&snap, &designcraft_compose::Cache::new());
    let bytes = bundle::encode(&payload, &Limits::DEFAULT).expect("encodes");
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

/// The outline fallback clips a table nested in a cell to that cell, as the renderer does, though the
/// cell's text is not clipped.
#[test]
fn the_outline_fallback_clips_a_nested_table_to_its_cell() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(swatch("Sky", Color::rgb(0.25, 0.5, 1.0)));
    let layer = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 436.0, 436.0), layer, "", ParaFormat::default()).unwrap();
    // Twice as wide as its cell; its tinted fills tell its cells from everything else.
    let mut inner = Table::new(78, 1, 2, 0, 0, 180.0);
    for c in 0..2 {
        let cell = inner.cell_mut(0, c).unwrap();
        cell.fill = "Sky".into();
        cell.fill_tint = 0.5;
    }
    let mut outer = Table::new(77, 1, 2, 0, 0, 200.0);
    assert!(!outer.cell(0, 0).unwrap().clip_text);
    outer.cell_mut(0, 0).unwrap().text.insert_table(0, inner);
    d.story_mut(sid).unwrap().insert_table(0, outer);
    let snap = crate::clipboard::ClipSnapshot { doc: Arc::new(d), origin: 0.0, source: None, copy: None };
    let p = super::to_objects(&snap, &designcraft_compose::Cache::new());
    let mut all = Vec::new();
    walk(&p.nodes, &mut all);
    let text = all.iter().find(|n| matches!(n.kind, co::NodeKind::Text(_))).expect("the text node");
    let Some(co::Fallback::Nodes(fallback)) = &text.fallback else { panic!("an outline fallback") };
    // Each tinted fill path, and whether a clipping group holds it.
    fn tinted(nodes: &[co::Node], clipped: bool, out: &mut Vec<bool>) {
        for n in nodes {
            match &n.kind {
                co::NodeKind::Group(g) => tinted(&g.children, clipped || g.clip == co::ClipMode::Outline, out),
                co::NodeKind::Path(p) if p.fills.iter().any(|f| matches!(f, co::Paint::Solid(s) if s.tint.is_some())) => out.push(clipped),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    tinted(fallback, false, &mut found);
    assert_eq!(found.len(), 2, "the nested table's two fills");
    assert!(found.iter().all(|&c| c), "the nested table is clipped to its cell: {found:?}");
}

/// The craft-libs sample, pasted as objects.
fn sample_clipping() -> (ClipSnapshot, co::Report) {
    let bytes = bundle::encode(&fixtures::vector(), &Limits::DEFAULT).expect("encodes");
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
    assert!((size.width() - width).abs() < 1e-6 && size.x0.abs() < 1e-6 && size.y0.abs() < 1e-6, "the table's width, from its top left: {size:?}");
    let placed = fixtures::vector().nodes.iter().find(|n| matches!(n.kind, co::NodeKind::Table(_))).and_then(|n| n.transform).unwrap();
    assert_eq!(frame.xf, placed, "the frame's top left sits where the table node's was");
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
    assert!(placement.left_indent > 0.0, "{placement:?}");
    assert!(t.options.space_before > 0.0, "the paragraph's space before is the table's: {:?}", t.options);
    assert_eq!(st.tables.len(), 1);
}

/// A table pasted inside a paragraph gets a paragraph of its own, and the text on both sides of the
/// caret keeps the paragraph's style.
#[test]
fn a_table_pasted_inside_a_paragraph_keeps_its_style_on_both_sides() {
    let mut s = crate::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "XY"})).unwrap()["id"].as_u64().unwrap();
    let sid = s.doc().unwrap().doc.item(ItemId(id)).unwrap().text_frame().unwrap().story;
    s.edit(|d, _| {
        let para = designcraft_doc::ParaAttrs { space_after: Some(9.0), ..Default::default() };
        let body = designcraft_doc::ParagraphStyle {
            name: "Body".into(),
            based_on: None,
            next_style: None,
            para,
            chars: Default::default(),
            shortcut: String::new(),
        };
        d.styles_mut().paragraph.push(body);
        d.story_mut(sid).unwrap().paras[0].style = "Body".into();
        Ok(())
    })
    .unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 1, "focus": 1})).unwrap();
    s.text_clipboard = text_from_objects(&fixtures::vector_decoded());
    s.execute("edit.paste", &json!({})).unwrap();
    let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
    st.check().unwrap();
    assert!(st.text.starts_with('X') && st.text.ends_with(&format!("{TABLE_ANCHOR}\nY")), "{:?}", st.text);
    let styles: Vec<&str> = st.paras.iter().map(|p| p.style.as_str()).collect();
    assert_eq!((styles.first(), styles.last()), (Some(&"Body"), Some(&"Body")), "{styles:?}");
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
    // Rows shorter than their text: DesignCraft sets them taller.
    let mut payload = fixtures::vector();
    for n in &mut payload.nodes {
        if let co::NodeKind::Table(t) = &mut n.kind {
            t.rows.iter_mut().for_each(|r| r.height = 1.0);
        }
    }
    let bytes = bundle::encode(&payload, &Limits::DEFAULT).expect("encodes");
    s.clipboard = Some(from_objects(bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes")).expect("converts").0);
    s.text_clipboard = None;
    let ids = s.execute("edit.paste", &json!({})).unwrap()["ids"].clone();
    let d = &s.doc().unwrap().doc;
    let holds_table = |id: &serde_json::Value| {
        let story = d.item(ItemId(id.as_u64().unwrap())).and_then(|it| d.story(it.text_frame()?.story));
        story.is_some_and(|st| st.text == TABLE_ANCHOR.to_string() && st.para_table(0).is_some_and(|t| is_price_table(t)))
    };
    let frames: Vec<ItemId> = ids.as_array().unwrap().iter().filter(|id| holds_table(id)).map(|id| ItemId(id.as_u64().unwrap())).collect();
    assert_eq!(frames.len(), 1, "one new frame holds the table");
    let sid = d.item(frames[0]).and_then(|it| it.text_frame()).unwrap().story;
    assert!(!designcraft_compose::compose_story(d, sid, &Default::default()).is_overset(), "the frame holds every row as DesignCraft sets them");
}

/// A payload of `table` placed at the origin, encoded and decoded as a paste reads it.
fn decoded_table(payload_of: impl FnOnce(&mut co::Payload) -> co::Table) -> craft_objects::Decoded {
    let mut payload = co::Payload::new(co::Generator { app: "test".into(), version: "1".into() });
    let table = payload_of(&mut payload);
    payload.nodes.push(co::Node::new(co::NodeId(1), co::NodeKind::Table(table)));
    let bytes = bundle::encode(&payload, &Limits::DEFAULT).expect("encodes");
    bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes")
}

/// craft-objects takes tables far bigger than DesignCraft holds: the sample's placed table one
/// column over DesignCraft's limit pastes nothing of the table and says so; the rest pastes.
#[test]
fn a_table_over_designcrafts_limits_pastes_as_a_reported_loss() {
    let mut payload = fixtures::vector();
    let node = payload.nodes.iter_mut().find(|n| matches!(n.kind, co::NodeKind::Table(_))).expect("the placed table");
    node.kind = co::NodeKind::Table(co::Table::new(vec![2.0; designcraft_doc::MAX_TABLE_COLS + 1], vec![co::TableRow::new(10.0)]));
    let bytes = bundle::encode(&payload, &Limits::DEFAULT).expect("encodes");
    let (snap, report) = from_objects(bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes")).expect("converts");
    assert!(report.dropped().contains(&co::Feature::Table), "{:?}", report.dropped());
    let tables: Vec<&Arc<Table>> = snap.doc.stories.values().flat_map(|st| st.tables.values()).collect();
    assert_eq!(tables.len(), 1, "only the inline table pastes");
    assert!(tables[0].ncols() <= designcraft_doc::MAX_TABLE_COLS);
}

/// A right-to-left table from another app, with a cell spanning two columns, reads in DesignCraft's
/// reading order: columns and cells reversed, the merged cell keeping its spans.
#[test]
fn a_foreign_right_to_left_table_with_a_merged_cell_reads_in_reading_order() {
    let decoded = decoded_table(|p| {
        p.fonts.push(co::Font::new("Helvetica", "Regular"));
        let mut story = |text: &str| {
            p.stories.push(co::Story {
                text: text.into(),
                paragraphs: vec![co::Paragraph::default()],
                runs: vec![co::Run::new(text.len(), co::CharAttrs::new(co::FontId(0), 10.0))],
                ..Default::default()
            });
            Some(co::StoryId(p.stories.len() as u32 - 1))
        };
        // As drawn, left to right: "Wide" over the first two columns, then "B"; "C", "D", "E".
        let mut t = co::Table::new(vec![10.0, 20.0, 30.0], vec![co::TableRow::new(12.0), co::TableRow::new(12.0)]);
        t.direction = co::Direction::Rtl;
        let texts = [story("Wide"), None, story("B"), story("C"), story("D"), story("E")];
        for (cell, text) in t.cells.iter_mut().zip(texts) {
            cell.story = text;
        }
        t.cells[0].col_span = std::num::NonZeroU32::new(2).unwrap();
        t.cells[1].covered = true;
        t
    });
    let mut r = Reader::new(Document::new(&NewDocument::default()), &decoded.payload, decoded.report.clone());
    let co::NodeKind::Table(pasted) = &decoded.payload.nodes[0].kind else { panic!("a table node") };
    let t = table_in(&mut r, pasted, 9).expect("reads");
    t.check().unwrap();
    assert_eq!(t.options.direction, TextDirection::RightToLeft);
    assert_eq!(t.columns.iter().map(|c| c.width).collect::<Vec<_>>(), [30.0, 20.0, 10.0], "columns in reading order");
    let text = |r: usize, c: usize| t.cell(r, c).map(|x| x.text.text.clone()).unwrap_or_default();
    assert_eq!((text(0, 0), text(0, 1)), ("B".to_string(), "Wide".to_string()));
    let wide = t.cell(0, 1).unwrap();
    assert_eq!((wide.row_span, wide.col_span), (1, 2), "the merged cell spans the last two columns in reading order");
    assert_eq!(t.owner(0, 2), (0, 1));
    assert_eq!([text(1, 0), text(1, 1), text(1, 2)], ["E", "D", "C"]);
}

/// Dotted table cell borders export with a 3x weight pitch and round-trip back as `StrokeType::Dotted`,
/// while legacy 2x weight dotted borders also read back as `StrokeType::Dotted`.
#[test]
fn dotted_table_borders_round_trip_and_accept_legacy_pitch() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 436.0, 436.0), layer, "", ParaFormat::default()).unwrap();
    let mut source = Table::new(7, 1, 1, 0, 0, 120.0);
    let cell = source.cell_mut(0, 0).unwrap();
    cell.strokes[0] = CellStroke { weight: 4.0, kind: StrokeType::Dotted, ..Default::default() };
    cell.border_overrides[0] = true;
    cell.stroke_defined[0] = true;
    d.story_mut(sid).unwrap().insert_table(0, source);
    let source = d.story(sid).unwrap().tables[&7].clone();

    let cache = designcraft_compose::Cache::new();
    let generator = co::Generator { app: "DesignCraft".into(), version: "test".into() };
    let mut w = Writer::new(&d, &cache, generator);
    let (written, lost) = table_out(&mut w, sid, &source);
    assert!(!lost);
    let fmt_id = written.cells[0].format.expect("top cell format");
    let top_stroke = written.formats[fmt_id.0 as usize].borders.top.as_ref().expect("top border stroke");
    assert_eq!(top_stroke.cap, co::Cap::Round);
    assert_eq!(top_stroke.dash, vec![0.0, 12.0]);

    let node = w.node(co::NodeKind::Table(written));
    w.payload.nodes.push(node);
    let bytes = bundle::encode(&w.payload, &Limits::DEFAULT).expect("encodes");
    let decoded = bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes");
    let mut r = Reader::new(Document::new(&NewDocument::default()), &decoded.payload, decoded.report.clone());
    let co::NodeKind::Table(pasted) = &decoded.payload.nodes[0].kind else { panic!("a table node") };
    let round_tripped = table_in(&mut r, pasted, 9).expect("reads");
    assert_eq!(round_tripped.cell(0, 0).unwrap().strokes[0].kind, StrokeType::Dotted);

    let legacy = decoded_table(|_| {
        let mut t = co::Table::new(vec![120.0], vec![co::TableRow::new(24.0)]);
        let mut s = co::Stroke::new(co::Paint::Solid(co::Solid::default()), 4.0);
        s.cap = co::Cap::Round;
        s.dash = vec![0.0, 8.0];
        let mut fmt = co::CellFormat::default();
        fmt.borders.top = Some(s);
        t.formats.push(fmt);
        t.cells[0].format = Some(co::CellFormatId(0));
        t
    });
    let mut r = Reader::new(Document::new(&NewDocument::default()), &legacy.payload, legacy.report.clone());
    let co::NodeKind::Table(pasted) = &legacy.payload.nodes[0].kind else { panic!("a table node") };
    let legacy_in = table_in(&mut r, pasted, 10).expect("reads legacy");
    assert_eq!(legacy_in.cell(0, 0).unwrap().strokes[0].kind, StrokeType::Dotted);
}
