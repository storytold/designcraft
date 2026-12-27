//! IDML round-trip tests (the sample magazine) and the interchange commands.

use designcraft_doc::{Document, ItemId};
use serde_json::json;

use crate::Session;

/// Every item of a spread list in order, flattened (pre-order).
fn items(spreads: &[std::sync::Arc<designcraft_doc::Spread>]) -> Vec<(ItemId, designcraft_geom::Rect)> {
    let mut v = Vec::new();
    for sp in spreads {
        for it in &sp.items {
            it.walk(&mut |i| v.push((i.id, i.bounds())));
        }
    }
    v
}

/// Thread order of every story as positions in the flattened item list.
fn positions(d: &Document) -> Vec<Vec<usize>> {
    let all: Vec<ItemId> = items(&d.spreads).into_iter().chain(items(&d.parents)).map(|(id, _)| id).collect();
    d.stories.values().map(|s| s.frames.iter().map(|f| all.iter().position(|i| i == f).expect("frame")).collect()).collect()
}

#[test]
fn magazine_round_trips_through_idml() {
    let d = crate::sample::magazine();
    let bytes = designcraft_idml::export_idml(&d);
    let back = designcraft_idml::import_idml(&bytes).unwrap();
    assert_eq!(back.page_count(), d.page_count());
    assert_eq!(back.spreads.len(), d.spreads.len());
    assert_eq!(back.parents.len(), d.parents.len());
    assert_magazine_stories(&d, &back);
    assert_magazine_styles(&d, &back);
    assert_magazine_geometry(&d, &back);
    assert_magazine_assets(&d, &back);
}

fn assert_magazine_stories(d: &Document, back: &Document) {
    // Stories: same text in the same order, same styles applied.
    let ta: Vec<&str> = d.stories.values().map(|s| s.text.as_str()).collect();
    let tb: Vec<&str> = back.stories.values().map(|s| s.text.as_str()).collect();
    assert_eq!(ta, tb);
    for (a, b) in d.stories.values().zip(back.stories.values()) {
        let sa: Vec<&str> = a.paras.iter().map(|p| p.style.as_str()).collect();
        let sb: Vec<&str> = b.paras.iter().map(|p| p.style.as_str()).collect();
        assert_eq!(sa, sb);
        let ca: Vec<(usize, &str)> = a.chars.iter().map(|r| (r.len, r.format.style.as_str())).collect();
        let cb: Vec<(usize, &str)> = b.chars.iter().map(|r| (r.len, r.format.style.as_str())).collect();
        assert_eq!(ca, cb);
        for (ra, rb) in a.chars.iter().zip(&b.chars) {
            assert_eq!(ra.format.over, rb.format.over);
        }
        for (pa, pb) in a.paras.iter().zip(&b.paras) {
            assert_eq!(pa.para, pb.para);
        }
    }
}

fn assert_magazine_styles(d: &Document, back: &Document) {
    // Styles and swatches by name.
    for s in &d.styles.paragraph {
        let b = back.styles.para(&s.name).unwrap_or_else(|| panic!("paragraph style {}", s.name));
        if s.name != designcraft_doc::NO_PARA_STYLE {
            assert_eq!(b.chars, s.chars, "{}", s.name);
            assert_eq!(b.para, s.para, "{}", s.name);
        }
    }
    for s in &d.styles.character {
        let b = back.styles.char_style(&s.name).unwrap_or_else(|| panic!("character style {}", s.name));
        assert_eq!(b.chars, s.chars);
    }
    for s in &d.swatches {
        let b = back.swatch(&s.name).unwrap_or_else(|| panic!("swatch {}", s.name));
        assert_eq!(b.value, s.value, "{}", s.name);
    }
}

fn assert_magazine_geometry(d: &Document, back: &Document) {
    // Frame geometry (document and parent spreads), pages.
    for (sa, sb) in [(&d.spreads, &back.spreads), (&d.parents, &back.parents)] {
        let (ia, ib) = (items(sa), items(sb));
        assert_eq!(ia.len(), ib.len());
        for ((_, a), (_, b)) in ia.iter().zip(&ib) {
            let close = (a.x0 - b.x0).abs() < 0.01 && (a.y0 - b.y0).abs() < 0.01 && (a.x1 - b.x1).abs() < 0.01 && (a.y1 - b.y1).abs() < 0.01;
            assert!(close, "{a:?} vs {b:?}");
        }
        for (pa, pb) in sa.iter().flat_map(|s| s.pages.iter()).zip(sb.iter().flat_map(|s| s.pages.iter())) {
            assert!((pa.x - pb.x).abs() < 0.01 && pa.side == pb.side && pa.margins == pb.margins && pa.columns == pb.columns);
            assert_eq!(pa.parent.is_some(), pb.parent.is_some());
        }
    }
    // Threads: the same frames in the same order.
    assert_eq!(positions(d), positions(back));
    assert!(back.stories.values().any(|s| s.frames.len() == 2));
}

fn assert_magazine_assets(d: &Document, back: &Document) {
    // Images are embedded.
    assert_eq!(back.assets.len(), d.assets.len());
    for (a, b) in d.assets.values().zip(back.assets.values()) {
        assert_eq!(a.data, b.data);
        assert_eq!(a.pixels, b.pixels);
    }
    // A second round trip is stable.
    let again = designcraft_idml::import_idml(&designcraft_idml::export_idml(back)).unwrap();
    assert_eq!(items(&again.spreads).len(), items(&back.spreads).len());
}

/// A one-page IDML package: two threaded frames side by side, 19 lines each (10 pt on 12 pt),
/// paragraphs of `lines` forced-break lines in style `Body`, which carries `body_attrs`.
fn keep_lines_idml(body_attrs: &str, lines: &[usize]) -> Vec<u8> {
    use std::io::Write;
    let paras: String = lines
        .iter()
        .enumerate()
        .map(|(p, &n)| {
            let text = (0..n).map(|k| format!("P{p} line {k}")).collect::<Vec<_>>().join("\u{2028}");
            format!(
                r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{text}</Content>{}</CharacterStyleRange></ParagraphStyleRange>"#,
                if p + 1 < lines.len() { "<Br/>" } else { "" }
            )
        })
        .collect();
    let frame = |me: &str, x: f64, prev: &str, next: &str| {
        // 236 pt tall: 19 lines of 12 pt leading, whether or not the last line's descent must fit.
        let pts: String = [(x, 36.0), (x, 272.0), (x + 180.0, 272.0), (x + 180.0, 36.0)]
            .iter()
            .map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#))
            .collect();
        format!(
            r#"<TextFrame Self="{me}" ParentStory="s1" PreviousTextFrame="{prev}" NextTextFrame="{next}" ItemTransform="1 0 0 1 0 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties></TextFrame>"#
        )
    };
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0" Self="d">
<DocumentPreference PageWidth="450" PageHeight="312" FacingPages="false"/>
<RootCharacterStyleGroup Self="rc"><CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/></RootCharacterStyleGroup>
<RootParagraphStyleGroup Self="rp">
<ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12"/>
<ParagraphStyle Self="ParagraphStyle/Body" Name="Body" PointSize="10" {body_attrs}><Properties><BasedOn type="object">ParagraphStyle/$ID/[No paragraph style]</BasedOn><Leading type="unit">12</Leading></Properties></ParagraphStyle>
</RootParagraphStyleGroup>
<Story Self="s1">{paras}</Story>
<Spread Self="sp1" ItemTransform="1 0 0 1 0 0"><Page Self="p1" GeometricBounds="0 0 312 450" ItemTransform="1 0 0 1 0 0"/>{}{}</Spread>
</Document>"#,
        frame("t1", 36.0, "n", "t2"),
        frame("t2", 234.0, "t1", "n")
    );
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(b"application/vnd.adobe.indesign-idml-package").unwrap();
    w.start_file("designmap.xml", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(designmap.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

/// Lines of paragraph `para` in each frame of the story.
fn para_lines_per_frame(d: &Document, para: usize) -> Vec<usize> {
    let sid = *d.stories.keys().next().unwrap();
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    cs.frames.iter().map(|f| f.lines.iter().filter(|l| l.para == para).count()).collect()
}

/// Keep Lines Together without a mode in the IDML: InDesign's default, at start/end of paragraph.
/// A 10-line paragraph starting 6 lines above the first frame's bottom splits 6/4.
#[test]
fn idml_keep_lines_without_mode_split_at_start_and_end() {
    let keep = r#"KeepLinesTogether="true" KeepFirstLines="2" KeepLastLines="2""#;
    let d = designcraft_idml::import_idml(&keep_lines_idml(keep, &[13, 10, 2])).unwrap();
    assert_eq!(para_lines_per_frame(&d, 0), [13, 0]);
    assert_eq!(para_lines_per_frame(&d, 1), [6, 4]);
    // All lines in paragraph, written explicitly: the paragraph moves whole.
    let d = designcraft_idml::import_idml(&keep_lines_idml(&format!(r#"{keep} KeepAllLinesTogether="true""#), &[13, 10, 2])).unwrap();
    assert_eq!(para_lines_per_frame(&d, 1), [0, 10]);
}

/// A document saved in format 1 with Keep Lines Together and no mode still keeps all lines
/// together after loading; saved now, it keeps lines at start/end of paragraph.
#[test]
fn format_1_keep_lines_without_mode_lays_out_all_lines() {
    use std::io::Write;
    let d = designcraft_idml::import_idml(&keep_lines_idml(r#"KeepLinesTogether="true""#, &[13, 10, 2])).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.start_file("meta.json", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(br#"{"format": "designcraft", "version": 1}"#).unwrap();
    w.start_file("document.json", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(&serde_json::to_vec(&d).unwrap()).unwrap();
    let v1 = designcraft_format::load(&w.finish().unwrap().into_inner()).unwrap();
    assert_eq!(para_lines_per_frame(&v1, 1), [0, 10]);
    let now = designcraft_format::load(&designcraft_format::save(&d).unwrap()).unwrap();
    assert_eq!(para_lines_per_frame(&now, 1), [6, 4]);
}

#[test]
fn idml_commands() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let r = s.execute("file.exportIdml", &json!({})).unwrap();
    let b64 = r["base64"].as_str().unwrap().to_string();
    let r = s.execute("file.openIdml", &json!({"base64": b64, "name": "copy.idml"})).unwrap();
    let i = r["index"].as_u64().unwrap() as usize;
    assert_eq!(s.doc().unwrap().doc.title, "copy");
    assert_eq!(s.doc().unwrap().doc.page_count(), 4);
    assert!(s.doc().unwrap().path.is_none());
    // openBytes recognises the package too.
    let r = s.execute("file.openBytes", &json!({"base64": b64, "name": "again.idml"})).unwrap();
    assert_eq!(r["index"].as_u64().unwrap() as usize, i + 1);
    assert!(s.execute("file.openIdml", &json!({})).is_err());
    let dir = std::env::temp_dir().join(format!("dc-idml-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("mag.idml").to_string_lossy().to_string();
    let r = s.execute("file.exportIdml", &json!({"path": p})).unwrap();
    assert!(r["bytes"].as_u64().unwrap() > 1000);
    s.execute("file.open", &json!({"path": p})).unwrap();
    assert_eq!(s.doc().unwrap().doc.title, "mag");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gradient_vector_round_trips_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.gradient", &json!({"from": [120, 180], "to": [280, 120]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let v = d.item(ItemId(id)).unwrap().fill.gradient_vector.unwrap();
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
    let it = back.spreads.iter().flat_map(|sp| sp.items.iter()).find(|i| i.fill.gradient_vector.is_some()).expect("a gradient item");
    let w = it.fill.gradient_vector.unwrap();
    for k in 0..4 {
        assert!((v[k] - w[k]).abs() < 1e-3, "{v:?} vs {w:?}");
    }
}

#[test]
fn open_type_features_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "1/2 Office"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 3})).unwrap();
    s.execute("type.openType", &json!({"feature": "frac"})).unwrap();
    s.execute("type.openType", &json!({"figures": "tabularOldstyle", "stylisticSets": [3]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
    let st = back.stories.values().find(|st| st.text.starts_with("1/2")).unwrap();
    let f = st.format_after(0).over.otf_features.clone().unwrap_or_default();
    assert!(designcraft_doc::otf::is_on(&f, "frac"), "{f:?}");
    assert_eq!(designcraft_doc::otf::figures(&f), "tabularOldstyle");
    assert_eq!(designcraft_doc::otf::stylistic_sets(&f), 0b100);
    // Text after the selection has no features of its own.
    let after = st.format_after(5).over.otf_features.clone().unwrap_or_default();
    assert!(!designcraft_doc::otf::is_on(&after, "frac") && designcraft_doc::otf::stylistic_sets(&after) == 0, "{after:?}");
}

#[test]
fn underline_options_render_and_round_trip() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Underlined words"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 10})).unwrap();
    s.execute("type.char", &json!({"attrs": {"underline": true, "underlineWeight": 3, "underlineOffset": 4, "underlineColor": "C=100 M=0 Y=0 K=0"}}))
        .unwrap();
    let d = s.doc().unwrap().doc.clone();
    let cs = designcraft_compose::compose_story(&d, designcraft_doc::StoryId(sid), &Default::default());
    let st = cs.styles.iter().find(|st| st.underline).unwrap();
    assert_eq!((st.underline_rule.weight, st.underline_rule.offset), (3.0, 4.0));
    assert_eq!(st.underline_rule.color, "C=100 M=0 Y=0 K=0");
    // Drawn in cyan, 4–7 pt under the baseline.
    let l = &cs.frames[0].lines[0];
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = 0;
    let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
    let x = l.glyphs[2].x as u32;
    let p = img.pixel(x, (l.baseline + 5.5) as u32);
    assert!(p[0] < 80 && p[2] > 150, "cyan underline: {p:?}");
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
    let story = back.stories.values().find(|x| x.text.starts_with("Underlined")).unwrap();
    let f = story.format_after(0);
    assert_eq!(f.over.underline_weight, Some(Some(3.0)));
    assert_eq!(f.over.underline_offset, Some(Some(4.0)));
    assert_eq!(f.over.underline_color.as_deref(), Some("C=100 M=0 Y=0 K=0"));
}

#[test]
fn newer_features_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // Nested and GREP styles on a paragraph style.
    s.execute("style.character.create", &json!({"name": "Lead", "chars": {"fontStyle": "Bold"}})).unwrap();
    s.execute(
        "style.paragraph.create",
        &json!({"name": "Intro", "para": {
            "nestedStyles": [{"style": "Lead", "through": false, "count": 2, "until": {"kind": "chars", "chars": ":"}}],
            "grepStyles": [{"style": "Lead", "pattern": "\\d+"}]
        }}),
    )
    .unwrap();
    // Cell and table styles on a table.
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 300], "content": "text", "text": ""})).unwrap();
    s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Black]", "insets": 5, "paragraphStyle": "Intro"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "header": "Head", "border": {"weight": 3, "color": "[Black]"}})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid"})).unwrap();
    // Type on a path.
    let line = s.execute("line.create", &json!({"a": [100, 500], "b": [400, 500]})).unwrap()["id"].as_u64().unwrap();
    s.execute("type.onPath", &json!({"id": line, "text": "On the line", "start": 12, "flip": true, "align": "center"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
    let intro = back.styles.para("Intro").unwrap();
    let ns = intro.para.nested_styles.clone().unwrap();
    assert_eq!(ns[0].style, "Lead");
    assert_eq!((ns[0].through, ns[0].count), (false, 2));
    assert_eq!(ns[0].until, designcraft_doc::NestedUntil::Chars(":".into()));
    assert_eq!(intro.para.grep_styles.clone().unwrap()[0].pattern, "\\d+");
    let head = back.styles.cell.iter().find(|c| c.name == "Head").unwrap();
    assert_eq!((head.fill.as_deref(), head.insets, head.paragraph_style.as_deref()), (Some("[Black]"), Some([5.0; 4]), Some("Intro")));
    let grid = back.styles.table.iter().find(|t| t.name == "Grid").unwrap();
    assert_eq!(grid.header.as_deref(), Some("Head"));
    assert_eq!(grid.border.as_ref().unwrap().weight, 3.0);
    let t = back.stories.values().flat_map(|st| st.tables.values()).next().unwrap();
    assert_eq!(t.style, "Grid");
    // The header cell's style comes from the table style's header region, so the file names no
    // style on the cell and it reads back region-derived, with the header region still giving Head.
    assert_eq!(t.cell(0, 0).unwrap().direct_style(), None);
    assert_eq!(back.styles.table_style_of(t).region_styles(t, 0, 0).last().map(String::as_str), Some("Head"));
    let pt = back
        .spreads
        .iter()
        .flat_map(|sp| sp.items.iter())
        .find_map(|it| match &it.content {
            designcraft_doc::Content::Text(tf) => tf.options.path.clone().map(|p| (p, tf.story)),
            _ => None,
        })
        .expect("type on a path");
    assert_eq!((pt.0.start, pt.0.flip, pt.0.align), (12.0, true, designcraft_doc::PathAlign::Center));
    assert_eq!(back.story(pt.1).unwrap().text, "On the line");
}

#[test]
fn named_lists_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("list.define", &json!({"name": "Steps", "continueAcrossStories": false})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "One\nTwo"})).unwrap();
    s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 3})).unwrap();
    s.execute("type.para", &json!({"attrs": {"listType": "numbers", "listName": "Steps", "startAt": 5}})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
    assert_eq!(back.settings.lists, vec![designcraft_doc::NumberedList { name: "Steps".into(), continue_across_stories: false }]);
    let st = back.stories.values().find(|st| st.text.starts_with("One")).unwrap();
    assert_eq!(st.paras[0].para.list_name.as_deref(), Some("Steps"));
    assert_eq!(st.paras[0].para.start_at, Some(Some(5)));
}

/// A PDF compatible .ai is placed as a PDF: the page asked for, and only a page it has.
#[test]
fn a_pdf_compatible_illustrator_file_places_the_page_asked_for() {
    let dir = std::env::temp_dir().join(format!("dc-ai-page-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (pdf, ai) = (dir.join("two.pdf"), dir.join("two.ai"));
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.execute("file.exportPdf", &json!({"path": pdf.to_string_lossy()})).unwrap();
    let mut bytes = std::fs::read(&pdf).unwrap();
    bytes.extend_from_slice(b"\n% /AIPrivateData1\n");
    std::fs::write(&ai, bytes).unwrap();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    assert!(t.execute("file.place", &json!({"path": ai.to_string_lossy(), "pdfPage": 3})).is_err());
    let r = t.execute("file.place", &json!({"path": ai.to_string_lossy(), "pdfPage": 2, "x": 20, "y": 30})).unwrap();
    let d = t.doc().unwrap().doc.clone();
    let g = d.item(ItemId(r["id"].as_u64().unwrap())).unwrap().graphic().unwrap().clone();
    assert_eq!(d.assets[&g.asset].page, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Placed PDF Page swaps the page of the selected placement alone, in the same frame and one undo
/// step; a page the file lacks is refused and changes nothing.
#[test]
fn placed_pdf_page_changes_one_placement_in_place_and_refuses_a_missing_page() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let b64 = s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    let place =
        |t: &mut Session, x: u32| t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "x": x, "y": 30})).unwrap()["id"].as_u64().unwrap();
    let (first, second) = (place(&mut t, 20), place(&mut t, 300));
    let shown = |t: &Session, id: u64| {
        let d = &t.doc().unwrap().doc;
        d.assets[&d.item(ItemId(id)).unwrap().graphic().unwrap().asset].page
    };
    let bounds = t.doc().unwrap().doc.item(ItemId(first)).unwrap().bounds();
    let info = t.execute("object.pdfPageInfo", &json!({"id": first})).unwrap();
    assert_eq!((info["page"].as_u64(), info["pages"].as_u64()), (Some(1), Some(2)));

    let before = (t.doc().unwrap().revision, t.doc().unwrap().history.undo.len());
    for page in [0, 3] {
        assert!(t.execute("object.pdfPage", &json!({"ids": [first], "page": page})).is_err());
    }
    assert!(t.execute("object.pdfPage", &json!({"ids": [first], "page": 2, "crop": "nope"})).is_err());
    assert_eq!((t.doc().unwrap().revision, t.doc().unwrap().history.undo.len()), before, "a refusal changes nothing");

    t.execute("object.pdfPage", &json!({"ids": [first], "page": 2})).unwrap();
    assert_eq!((shown(&t, first), shown(&t, second)), (1, 0));
    assert_eq!(t.doc().unwrap().doc.item(ItemId(first)).unwrap().bounds(), bounds);
    let links = t.execute("links.list", &json!({})).unwrap();
    assert!(links.as_array().unwrap().iter().any(|l| l["pdfPage"] == 2), "links.list reports the page shown");
    t.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&t, first), 0);
}

/// IDML says which page of a placed PDF shows and which box its graphic spans, so InDesign opens
/// it at the same size and position; importing it back gives the same page, crop and geometry.
#[test]
fn placed_pdf_page_and_crop_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
    let b64 = s.execute("file.exportPdf", &json!({"bleed": true})).unwrap()["base64"].as_str().unwrap().to_string();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    // Page 2, cropped to its trim box: the frame is smaller than the page with its bleed.
    let place = json!({"base64": b64, "name": "a.pdf", "pdfPage": 2, "pdfCrop": "trim", "width": 315, "x": 20, "y": 30});
    let r = t.execute("file.place", &place).unwrap();
    let d = t.doc().unwrap().doc.clone();
    let item = d.item(ItemId(r["id"].as_u64().unwrap())).unwrap();
    let (bounds, g) = (item.bounds(), item.graphic().unwrap().clone());
    assert_eq!(d.assets[&g.asset].page, 1);
    assert_eq!(d.assets[&g.asset].pdf_crop, designcraft_doc::PdfCrop::Trim);

    let bytes = designcraft_idml::export_idml(&d);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let mut spreads = String::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        if f.name().unwrap().starts_with("Spreads/") {
            std::io::Read::read_to_string(&mut f, &mut spreads).unwrap();
        }
    }
    let attr = spreads.split("<PDFAttribute ").nth(1).and_then(|a| a.split("/>").next()).expect("a PDFAttribute");
    assert!(attr.contains(r#"PageNumber="2""#) && attr.contains(r#"PDFCrop="CropTrim""#), "{attr}");
    assert!(spreads.contains(r#"<GraphicBounds Left="0" Top="0" Right="612" Bottom="792"/>"#), "the trim box");

    let back = crate::cmd::interchange::import(&bytes, None).unwrap();
    let bi = back.spreads.iter().flat_map(|sp| sp.items.iter()).find(|i| i.graphic().is_some()).unwrap();
    let bg = bi.graphic().unwrap();
    let ba = &back.assets[&bg.asset];
    assert_eq!((ba.page, ba.pdf_crop), (1, designcraft_doc::PdfCrop::Trim));
    let (want, got) = (d.assets[&g.asset].shown_box().unwrap(), ba.shown_box().expect("the trim box found on the page"));
    assert!(want.iter().zip(got).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?} vs {want:?}");
    let bb = bi.bounds();
    assert!([bb.x0 - bounds.x0, bb.y0 - bounds.y0, bb.x1 - bounds.x1, bb.y1 - bounds.y1].iter().all(|v| v.abs() < 1e-3), "{bb:?} vs {bounds:?}");
    assert!((bg.size.0 - g.size.0).abs() < 1e-3 && (bg.size.1 - g.size.1).abs() < 1e-3);
    let (a, b) = ((bi.xf * bg.xf).as_coeffs(), (item.xf * g.xf).as_coeffs());
    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3), "{a:?} vs {b:?}");

    // A page the PDF doesn't have imports, and the PDF export leaves it out with a warning.
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut body = String::new();
        std::io::Read::read_to_string(&mut f, &mut body).unwrap();
        out.start_file(f.name().unwrap(), zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, body.replace(r#"PageNumber="2""#, r#"PageNumber="4294967295""#).as_bytes()).unwrap();
    }
    let hostile = designcraft_idml::import_idml(&out.finish().unwrap().into_inner()).unwrap();
    assert_eq!(hostile.assets.values().map(|a| a.page).collect::<Vec<_>>(), [u32::MAX - 1]);
    t.edit(|doc, _| {
        *doc = hostile;
        Ok(())
    })
    .unwrap();
    let r = t.execute("file.exportPdf", &json!({})).unwrap();
    assert!(r["warnings"].to_string().contains("has no page 4294967295"), "{r}");
}

/// An IDML placed PDF cropped to its media box, without `GraphicBounds`: the graphic takes the
/// media box (the page with its 9 pt bleed).
#[test]
fn idml_placed_pdf_cropped_to_its_media_box_gets_media_box_bounds() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
    let b64 = s.execute("file.exportPdf", &json!({"bleed": true})).unwrap()["base64"].as_str().unwrap().to_string();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": "trim", "width": 630, "x": 0, "y": 0})).unwrap();
    let bytes = designcraft_idml::export_idml(&t.doc().unwrap().doc);

    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut edited = false;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut body).unwrap();
        if f.name().unwrap().starts_with("Spreads/") {
            let text = String::from_utf8(body).unwrap().replace(r#"PDFCrop="CropTrim""#, r#"PDFCrop="CropMedia""#);
            let start = text.find("<GraphicBounds ").unwrap();
            let end = start + text[start..].find("/>").unwrap() + 2;
            body = format!("{}{}", &text[..start], &text[end..]).into_bytes();
            edited = true;
        }
        out.start_file(f.name().unwrap(), zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, &body).unwrap();
    }
    assert!(edited);
    let back = crate::cmd::interchange::import(&out.finish().unwrap().into_inner(), None).unwrap();
    let g = back.spreads.iter().flat_map(|sp| sp.items.iter()).find_map(|i| i.graphic().cloned()).unwrap();
    let a = &back.assets[&g.asset];
    assert_eq!(a.pdf_crop, designcraft_doc::PdfCrop::Media);
    assert!((g.size.0 - 630.0).abs() < 1e-3 && (g.size.1 - 810.0).abs() < 1e-3, "{:?}", g.size);
    let b = a.shown_box().unwrap_or([0.0, 0.0, 1.0, 1.0]);
    assert!(b.iter().zip([0.0, 0.0, 1.0, 1.0]).all(|(x, y)| (x - y).abs() < 1e-6), "{b:?}");
}

/// A Bounding Box crop needs the page rendered to find its box. IDML import leaves that until
/// the graphic is drawn or exported (its `GraphicBounds` give its size), so opening a document
/// doesn't render every placed PDF; drawing and PDF export find the same box placing it did.
#[test]
fn idml_bounding_box_crop_is_measured_when_drawn_not_on_import() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [100, 200, 300, 260], "content": "unassigned"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    let b64 = s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": "contentVisible", "width": 200, "x": 20, "y": 30})).unwrap();
    let placed = t.doc().unwrap().doc.assets.values().next().unwrap().shown_box().expect("placing measures the box");
    assert!(placed[0] > 0.1 && placed[2] < 0.6, "the drawn rectangle, not the page: {placed:?}");

    let bytes = designcraft_idml::export_idml(&t.doc().unwrap().doc);
    let back = crate::cmd::interchange::import(&bytes, None).unwrap();
    let a = back.assets.values().next().unwrap();
    assert_eq!(a.pdf_crop, designcraft_doc::PdfCrop::ContentVisible);
    assert!(a.content_box_pending(), "import didn't render the page: {:?}", a.pdf_box);
    let close = |b: [f64; 4]| b.iter().zip(placed).all(|(x, y)| (x - y).abs() < 1e-9);
    let drawn = designcraft_render::shown_box(a).expect("drawing measures the box");
    assert!(close(drawn), "{drawn:?} vs {placed:?}");
    let boxed = crate::cmd::interchange::with_pdf_boxes(&back);
    let exported = boxed.assets.values().next().unwrap().shown_box().expect("PDF export gets the box");
    assert!(close(exported), "{exported:?} vs {placed:?}");
}

/// InDesign records a Bounding Box crop's box in the IDML (`GraphicBounds`, in the PDF page's
/// user space) and sets the graphic's size and position against it. That box can be larger than
/// the one DesignCraft measures. Stretching the measured box over the recorded size scaled the art
/// up unevenly and pushed its edges out of the frame: a chart's top and right labels were cut off
/// (#3737). A recorded box that doesn't hold the page's drawing is for another file: measured.
#[test]
fn idml_bounding_box_crop_takes_the_box_the_document_recorded() {
    // A placed PDF whose page draws one rectangle, about 100..300 x 532..592 in user space (y up).
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [100, 200, 300, 260], "content": "unassigned"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    let b64 = s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": "contentVisible", "width": 200, "x": 20, "y": 30})).unwrap();
    let bytes = designcraft_idml::export_idml(&t.doc().unwrap().doc);
    let with_bounds = |bounds: &str| -> Document {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let mut body = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut body).unwrap();
            if f.name().unwrap().starts_with("Spreads/") {
                let text = String::from_utf8(body).unwrap();
                let start = text.find("<GraphicBounds ").unwrap();
                let end = start + text[start..].find("/>").unwrap() + 2;
                body = format!("{}{bounds}{}", &text[..start], &text[end..]).into_bytes();
            }
            out.start_file(f.name().unwrap(), zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut out, &body).unwrap();
        }
        crate::cmd::interchange::import(&out.finish().unwrap().into_inner(), None).unwrap()
    };
    let close = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
    // DesignCraft's own export writes the box it measured when the file was placed.
    let own = crate::cmd::interchange::import(&bytes, None).unwrap();
    let measured = designcraft_render::shown_box(own.assets.values().next().unwrap()).expect("drawing finds the box");
    assert!(measured[0] > 0.1 && measured[2] < 0.6, "the drawn rectangle, not the page: {measured:?}");

    // Recorded about 10 pt out from the rectangle on every side (InDesign writes x0, y0, x1, y1).
    let d = with_bounds(r#"<GraphicBounds Left="90" Top="522" Right="310" Bottom="602"/>"#);
    let a = d.assets.values().next().unwrap();
    let g = d.spreads.iter().flat_map(|sp| sp.items.iter()).find_map(|i| i.graphic().cloned()).unwrap();
    assert!((g.size.0 - 220.0).abs() < 1e-9 && (g.size.1 - 80.0).abs() < 1e-9, "{:?}", g.size);
    let drawn = designcraft_render::shown_box(a).expect("drawing finds the box");
    let recorded = [90.0 / 612.0, 190.0 / 792.0, 310.0 / 612.0, 270.0 / 792.0];
    assert!(close(drawn, recorded), "{drawn:?} vs {recorded:?}");
    // So the page keeps its own size in graphic space: the art isn't scaled.
    let page = (g.size.0 / (drawn[2] - drawn[0]), g.size.1 / (drawn[3] - drawn[1]));
    assert!((page.0 - 612.0).abs() < 1e-6 && (page.1 - 792.0).abs() < 1e-6, "{page:?}");
    let boxed = crate::cmd::interchange::with_pdf_boxes(&d);
    let exported = boxed.assets.values().next().unwrap().shown_box().expect("PDF export gets the box");
    assert!(close(exported, recorded), "{exported:?} vs {recorded:?}");

    // A box that leaves out part of the drawing, or reaches off the page, isn't this file's, nor
    // are bounds from 0,0 that only give a size: the box is measured.
    for bounds in [
        r#"<GraphicBounds Left="110" Top="522" Right="310" Bottom="602"/>"#,
        r#"<GraphicBounds Left="90" Top="522" Right="310" Bottom="900"/>"#,
        r#"<GraphicBounds Left="0" Top="0" Right="200" Bottom="60"/>"#,
    ] {
        let d = with_bounds(bounds);
        let drawn = designcraft_render::shown_box(d.assets.values().next().unwrap()).expect("drawing measures the box");
        assert!(close(drawn, measured), "{bounds}: {drawn:?} vs {measured:?}");
    }
}

/// Export IDML writes a Bounding Box crop as InDesign does: its `GraphicBounds` are the box it is
/// drawn with, in the PDF page's user space, and its transform maps the graphic onto that box.
/// Read back, the package crops to the same box and draws the art where it was, also when the
/// graphic's size is no longer its box's (a file relinked after placing) and bounds from 0,0
/// to that size would hold the drawing.
#[test]
fn idml_export_writes_a_bounding_box_crop_as_the_box_it_draws() {
    // A placed PDF whose page draws one rectangle, about 100..300 x 532..592 in user space (y up).
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [100, 200, 300, 260], "content": "unassigned"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    let b64 = s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": "contentVisible", "width": 200, "x": 20, "y": 30})).unwrap();
    let placed: Document = (*t.doc().unwrap().doc).clone();
    let pdf = placed.assets.values().next().unwrap().data.load().unwrap();
    let measured = designcraft_render::shown_box(placed.assets.values().next().unwrap()).expect("drawing measures the box");
    let user = designcraft_render::pdf_user_box(&pdf, 0, measured).unwrap();
    assert!(user[0] > 95.0 && user[1] > 525.0 && user[2] < 305.0 && user[3] < 600.0, "the rectangle: {user:?}");
    let close = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    // Where the page's rendered box lands on the spread: the item's and graphic's transforms,
    // over the graphic's size.
    let graphic = |d: &Document| {
        let i = d.spreads.iter().flat_map(|sp| sp.items.iter()).find(|i| i.graphic().is_some()).unwrap();
        let g = i.graphic().unwrap();
        (g.asset, i.xf * g.xf * designcraft_geom::Affine::scale_non_uniform(g.size.0, g.size.1))
    };
    for size in [None, Some((320.0, 600.0))] {
        let mut d = placed.clone();
        if let Some(size) = size {
            let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
            let i = sp.items.iter_mut().find(|i| i.graphic().is_some()).unwrap();
            if let designcraft_doc::Content::Graphic(g) = &mut std::sync::Arc::make_mut(i).content {
                g.size = size;
            }
        }
        let (bytes, _) =
            crate::cmd::interchange::idml_bytes(&d, &designcraft_idml::ExportOptions { embed_images: true, ..Default::default() }).unwrap();
        let bounds = graphic_bounds(&bytes);
        assert!(close(&bounds, &user), "{size:?}: {bounds:?} vs {user:?}");

        let back = crate::cmd::interchange::import(&bytes, None).unwrap();
        let drawn = designcraft_render::shown_box(back.assets.values().next().unwrap()).expect("drawing finds the box");
        assert!(close(&drawn, &measured), "{size:?}: {drawn:?} vs {measured:?}");
        let (before, after) = (graphic(&d).1, graphic(&back).1);
        assert!(close(&before.as_coeffs(), &after.as_coeffs()), "{size:?}: {before:?} vs {after:?}");
    }
}

/// The first graphic's `GraphicBounds` in IDML package `bytes`: Left, Top, Right, Bottom.
fn graphic_bounds(bytes: &[u8]) -> Vec<f64> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut spread = String::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        if f.name().unwrap().starts_with("Spreads/") {
            std::io::Read::read_to_string(&mut f, &mut spread).unwrap();
        }
    }
    let start = spread.find("<GraphicBounds ").unwrap();
    let el = &spread[start..start + spread[start..].find("/>").unwrap()];
    ["Left", "Top", "Right", "Bottom"]
        .iter()
        .map(|k| {
            let v = &el[el.find(&format!("{k}=\"")).unwrap() + k.len() + 2..];
            v[..v.find('"').unwrap()].parse().unwrap()
        })
        .collect()
}

/// Placing a PDF with a Bounding Box crop records the box it measures, in the page's user space,
/// so Export IDML writes that box even when the linked file is missing by then. Read back with the
/// file there again, the package crops to the box and draws the art where it was. A crop placed
/// before boxes were recorded, whose file can't be read, is written with only its size, and the
/// export says so.
#[test]
fn idml_export_writes_the_bounding_box_crop_of_a_link_that_is_missing() {
    // A placed PDF whose page draws one rectangle, about 100..300 x 532..592 in user space (y up).
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("a.pdf");
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [100, 200, 300, 260], "content": "unassigned"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    s.execute("file.exportPdf", &json!({"path": pdf.to_string_lossy()})).unwrap();
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    t.execute("file.place", &json!({"path": pdf.to_string_lossy(), "pdfCrop": "contentVisible", "width": 200, "x": 20, "y": 30})).unwrap();
    let placed: Document = (*t.doc().unwrap().doc).clone();
    let a = placed.assets.values().next().unwrap();
    assert!(a.data.is_linked());
    let measured = a.shown_box().expect("placing measures the box");
    let user = designcraft_render::pdf_user_box(&std::fs::read(&pdf).unwrap(), 0, measured).unwrap();
    let close = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    assert!(a.pdf_recorded_box.is_some_and(|b| close(&b, &user)), "{:?} vs {user:?}", a.pdf_recorded_box);

    // The link goes missing.
    let away = dir.path().join("away.pdf");
    std::fs::rename(&pdf, &away).unwrap();
    a.data.evict();
    assert!(a.data.load().is_err());
    let opts = designcraft_idml::ExportOptions { embed_images: false, ..Default::default() };
    let (bytes, warnings) = crate::cmd::interchange::idml_bytes(&placed, &opts).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(close(&graphic_bounds(&bytes), &user), "{:?} vs {user:?}", graphic_bounds(&bytes));
    // A crop placed before boxes were recorded: only its size, and a warning.
    let mut old = placed.clone();
    std::sync::Arc::make_mut(old.assets.values_mut().next().unwrap()).pdf_recorded_box = None;
    let (old_bytes, warnings) = crate::cmd::interchange::idml_bytes(&old, &opts).unwrap();
    assert!(warnings.len() == 1 && warnings[0].contains("Bounding Box crop"), "{warnings:?}");
    assert_eq!(graphic_bounds(&old_bytes)[..2], [0.0, 0.0]);

    // The file is back.
    std::fs::rename(&away, &pdf).unwrap();
    let back = crate::cmd::interchange::import(&bytes, Some(&dir.path().join("a.idml"))).unwrap();
    let drawn = designcraft_render::shown_box(back.assets.values().next().unwrap()).expect("drawing finds the box");
    assert!(close(&drawn, &measured), "{drawn:?} vs {measured:?}");
    let graphic = |d: &Document| {
        let i = d.spreads.iter().flat_map(|sp| sp.items.iter()).find(|i| i.graphic().is_some()).unwrap();
        let g = i.graphic().unwrap();
        i.xf * g.xf * designcraft_geom::Affine::scale_non_uniform(g.size.0, g.size.1)
    };
    let (before, after) = (graphic(&placed), graphic(&back));
    assert!(close(&before.as_coeffs(), &after.as_coeffs()), "{before:?} vs {after:?}");
}

/// A PDF file at `path` whose page draws one black rectangle, `rect` in page coordinates (y down).
fn write_rectangle_pdf(path: &std::path::Path, rect: [f64; 4]) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": rect, "content": "unassigned"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    s.execute("file.exportPdf", &json!({"path": path.to_string_lossy()})).unwrap();
}

/// Updating a changed PDF keeps its Bounding Box crop's recorded box while the new drawing fits in
/// it, so the art keeps its scale in the graphic's size (#3737). A drawing that outgrows the box is
/// measured, and the recorded box follows what is drawn, so Export IDML writes that box.
#[test]
fn updating_a_bounding_box_crop_keeps_its_box_while_the_drawing_fits() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("a.pdf");
    write_rectangle_pdf(&pdf, [100.0, 200.0, 300.0, 260.0]);
    let mut t = Session::new();
    t.execute("file.new", &json!({})).unwrap();
    t.execute("file.place", &json!({"path": pdf.to_string_lossy(), "pdfCrop": "contentVisible", "width": 200, "x": 20, "y": 30})).unwrap();
    crate::cmd::native_links::wait(&mut t);
    let asset = |t: &Session| t.doc().unwrap().doc.assets.values().next().unwrap().clone();
    let close = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let placed = asset(&t);
    let recorded = placed.pdf_recorded_box.expect("placing records the box");

    // The new version draws inside the old box: the crop stays.
    write_rectangle_pdf(&pdf, [120.0, 210.0, 280.0, 250.0]);
    assert_eq!(t.execute("links.update", &json!({})).unwrap()["updated"], 1);
    let a = asset(&t);
    assert_eq!(a.pdf_recorded_box, Some(recorded));
    assert!(close(&a.shown_box().unwrap(), &placed.shown_box().unwrap()), "{:?} vs {:?}", a.shown_box(), placed.shown_box());

    // A version that draws past it: measured, and recorded as drawn.
    write_rectangle_pdf(&pdf, [50.0, 150.0, 350.0, 300.0]);
    assert_eq!(t.execute("links.update", &json!({})).unwrap()["updated"], 1);
    let a = asset(&t);
    let shown = a.shown_box().unwrap();
    assert!(shown[2] - shown[0] > placed.shown_box().unwrap()[2] - placed.shown_box().unwrap()[0], "{shown:?}");
    let user = designcraft_render::pdf_user_box(&std::fs::read(&pdf).unwrap(), 0, shown).unwrap();
    assert!(a.pdf_recorded_box.is_some_and(|b| close(&b, &user)), "{:?} vs {user:?}", a.pdf_recorded_box);
}

/// File › Package's IDML copy writes a Bounding Box crop as Export IDML does: its box in the PDF
/// page's user space, also for a crop placed before boxes were recorded (#3737).
#[test]
fn package_idml_writes_a_bounding_box_crop_as_the_box_it_draws() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("a.pdf");
    write_rectangle_pdf(&pdf, [100.0, 200.0, 300.0, 260.0]);
    let mut t = Session::new();
    t.execute("file.new", &json!({"title": "Cropped"})).unwrap();
    t.execute("file.place", &json!({"path": pdf.to_string_lossy(), "pdfCrop": "contentVisible", "width": 200, "x": 20, "y": 30})).unwrap();
    crate::cmd::native_links::wait(&mut t);
    // As a document saved before placements recorded the box.
    let st = t.doc_mut().unwrap();
    let a = std::sync::Arc::make_mut(std::sync::Arc::make_mut(&mut st.doc).assets.values_mut().next().unwrap());
    a.pdf_recorded_box = None;
    let user = designcraft_render::pdf_user_box(&std::fs::read(&pdf).unwrap(), 0, a.shown_box().unwrap()).unwrap();
    let out = dir.path().join("package");
    let r = t.execute("file.package", &json!({"dir": out.to_string_lossy(), "idml": true, "pdf": false})).unwrap();
    let bounds = graphic_bounds(&std::fs::read(out.join("Cropped.idml")).unwrap());
    assert!(bounds.iter().zip(user).all(|(x, y)| (x - y).abs() < 1e-6), "{bounds:?} vs {user:?}");
    assert!(r["warnings"].as_array().is_none_or(|w| w.is_empty()), "{}", r["warnings"]);
}

#[test]
fn type_para_sets_a_drop_cap_that_survives_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.character.create", &json!({"name": "Initial", "chars": {"fontStyle": "Bold"}})).unwrap();
    let text = "Once upon a time there was a paragraph long enough to run beside its drop cap for a few lines and then some more.";
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 400], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 3, "focus": 3})).unwrap();
    s.execute("type.para", &json!({"attrs": {"dropCapLines": 3, "dropCapChars": 1, "dropCapStyle": "Initial", "dropCapAlignLeft": false}})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let cs = designcraft_compose::compose_story(&d, designcraft_doc::StoryId(sid), &Default::default());
    let lines = &cs.frames[0].lines;
    let dc = &lines[0].glyphs[0];
    assert_eq!(dc.byte, 0);
    assert!((lines[0].baseline + dc.y - lines[2].baseline).abs() < 1e-6, "on line 3's baseline");
    assert!(lines[0].drop_cap.is_some_and(|b| b.end == 1));
    let p = &d.story(designcraft_doc::StoryId(sid)).unwrap().paras[0].para;
    assert_eq!((p.drop_cap_lines, p.drop_cap_chars, p.drop_cap_style.as_deref()), (Some(3), Some(1), Some("Initial")));
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
    let p = &back.stories.values().find(|st| st.text.starts_with("Once")).unwrap().paras[0].para;
    assert_eq!((p.drop_cap_lines, p.drop_cap_chars, p.drop_cap_align_left), (Some(3), Some(1), Some(false)));
    // The drop cap's character style goes through IDML as a leading Dropcap nested style.
    assert_eq!(p.drop_cap_style.as_deref(), Some("Initial"));
    assert_eq!(p.nested_styles, Some(vec![designcraft_doc::NestedStyle::drop_cap("Initial")]));
}

/// Imported TOC definitions retain their settings and remain refreshable.
#[test]
fn table_of_contents_definition_round_trips_through_idml_and_updates() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let page = s.doc().unwrap().doc.page_count() + 1;
    s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
    let basic = designcraft_doc::story::BASIC_PARAGRAPH;
    s.execute(
        "toc.generate",
        &json!({"page": page, "title": "Inside", "titleStyle": basic, "createBookmarks": true, "entries": [
            {"style": "Cover Title", "level": 1, "pageNumber": "before", "separator": " ^ \u{E006} "},
            {"style": "Headline", "level": 2, "entryStyle": basic, "pageNumber": "none"},
        ]}),
    )
    .unwrap();
    let toc_text = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        d.story(d.tocs[0].story).unwrap().text.clone()
    };
    let before = s.doc().unwrap().doc.tocs[0].clone();
    let text = toc_text(&s);
    let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    s.execute("file.openIdml", &json!({"base64": b64, "name": "toc.idml"})).unwrap();
    let after = s.doc().unwrap().doc.tocs.first().cloned().expect("the TOC definition is imported");
    assert!(after.create_bookmarks);
    assert_eq!((&after.title, &after.title_style, &after.entries), (&before.title, &before.title_style, &before.entries));
    assert_eq!(toc_text(&s), text);
    s.execute("toc.update", &json!({})).unwrap();
    assert_eq!(toc_text(&s), text);
}

#[test]
fn parent_and_page_margins_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3})).unwrap();
    s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 48, "columns": 2})).unwrap();
    s.execute("layout.marginsAndColumns", &json!({"pages": [2], "margins": 100})).unwrap();
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
    let pages: Vec<(f64, u32, bool)> =
        (0..back.page_count()).filter_map(|i| back.page(i)).map(|p| (p.margins.top, p.columns.count, p.local_margins)).collect();
    assert_eq!(pages, vec![(48.0, 2, false), (48.0, 2, false), (100.0, 2, true)]);
    assert!(back.parents[0].pages.iter().all(|p| p.margins.top == 48.0 && p.columns.count == 2));
    // The imported pages still follow their parent.
    let mut d = back;
    std::sync::Arc::make_mut(&mut d.parents[0]).pages[1].margins.top = 60.0;
    d.sync_parent_margins();
    assert_eq!(d.page(0).unwrap().margins.top, 60.0);
    assert_eq!(d.page(2).unwrap().margins.top, 100.0);
}

#[test]
fn table_of_contents_character_styles_and_sort_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let page = s.doc().unwrap().doc.page_count() + 1;
    s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
    s.execute("style.character.create", &json!({"name": "TOC Number", "chars": {"fontStyle": "Bold"}})).unwrap();
    s.execute("style.character.create", &json!({"name": "TOC Dots"})).unwrap();
    s.execute(
        "toc.generate",
        &json!({"page": page, "entries": [
            {"style": "Cover Title", "level": 1, "pageNumberStyle": "TOC Number", "separatorStyle": "TOC Dots", "sort": true},
            {"style": "Headline", "level": 2},
        ]}),
    )
    .unwrap();
    let before = s.doc().unwrap().doc.tocs[0].clone();
    let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    s.execute("file.openIdml", &json!({"base64": b64, "name": "toc.idml"})).unwrap();
    let after = s.doc().unwrap().doc.tocs.first().cloned().expect("the TOC definition is imported");
    assert_eq!(after.entries, before.entries);
    let e = &after.entries[0];
    assert_eq!((e.page_number_style.as_deref(), e.separator_style.as_deref(), e.sort), (Some("TOC Number"), Some("TOC Dots"), true));
    let e = &after.entries[1];
    assert_eq!((e.page_number_style.as_deref(), e.separator_style.as_deref(), e.sort), (None, None, false));
}

/// A saved TOC style with Entire Book scope is written as including book documents. It reads back
/// as a Current Document style that keeps that preference and writes it again.
#[test]
fn an_entire_book_toc_style_keeps_its_book_preference_through_idml() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    s.execute("toc.style.save", &json!({"name": "Book", "scope": "entireBook", "styles": ["Headline"]})).unwrap();
    s.execute("toc.style.save", &json!({"name": "Local", "styles": ["Headline"]})).unwrap();
    for _ in 0..2 {
        let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
        s.execute("file.openIdml", &json!({"base64": b64, "name": "book-toc.idml"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let style = |name: &str| d.toc_styles.iter().find(|t| t.name == name).unwrap();
        assert_eq!(style("Book").scope, designcraft_doc::TocScope::CurrentDocument, "a file alone doesn't make a book-wide table");
        assert_eq!(style("Book").idml_include_book_documents, Some(true));
        assert_ne!(style("Local").idml_include_book_documents, Some(true));
    }
}

/// Several tables of contents keep their TOC styles through IDML; one made from no saved style
/// stays without one.
#[test]
fn tables_of_contents_and_their_toc_styles_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let page = s.doc().unwrap().doc.page_count() + 1;
    s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
    s.execute("toc.style.save", &json!({"name": "Contents", "styles": ["Headline"]})).unwrap();
    s.execute(
        "toc.style.save",
        &json!({"name": "Covers", "title": "Covers", "createBookmarks": true, "entries": [{"style": "Cover Title", "pageNumber": "before"}]}),
    )
    .unwrap();
    s.execute("toc.style.save", &json!({"name": "Bare", "styles": ["Headline"], "pageNumbers": false})).unwrap();
    // A saved style named as the style older exports wrote for their one table must stay a saved style.
    s.execute("toc.style.save", &json!({"name": "Table of Contents", "title": "Mine", "styles": ["Cover Title"]})).unwrap();
    for mut p in [
        json!({"style": "Table of Contents"}),
        json!({"style": "Contents"}),
        json!({"style": "Covers"}),
        json!({"style": "Bare"}),
        // Two tables without a style, and one whose settings differ from its style's.
        json!({"styles": ["Headline", "Cover Title"], "title": "All"}),
        json!({"styles": ["Cover Title"], "title": "Some"}),
        json!({"style": "Contents", "title": "Inside"}),
    ] {
        p["page"] = json!(page);
        p["replace"] = json!(false);
        s.execute("toc.generate", &p).unwrap();
    }
    let texts = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        d.tocs.iter().map(|t| (t.style.clone(), d.story(t.story).unwrap().text.clone())).collect::<Vec<_>>()
    };
    let before = s.doc().unwrap().doc.clone();
    let text = texts(&s);
    assert_eq!(text.len(), 7);
    let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
    s.execute("file.openIdml", &json!({"base64": b64, "name": "tocs.idml"})).unwrap();
    let after = s.doc().unwrap().doc.clone();
    assert_eq!(after.toc_styles, before.toc_styles);
    assert!(after.toc_styles.iter().any(|t| t.name == "Table of Contents" && t.title == "Mine"));
    assert!(after.tocs.iter().any(|t| t.style.as_deref() == Some("Table of Contents")));
    let settings = |d: &designcraft_doc::Document| {
        d.tocs.iter().map(|t| (t.style.clone(), t.title.clone(), t.entries.clone(), t.page_numbers, t.create_bookmarks)).collect::<Vec<_>>()
    };
    assert_eq!(settings(&after), settings(&before));
    assert_eq!(texts(&s), text);
    s.execute("toc.update", &json!({})).unwrap();
    assert_eq!(texts(&s), text);
}

/// `text` with the value after every `open` (up to the next `close`) set to `value`, and how
/// many values were replaced.
fn replace_values(text: &str, open: &str, close: char, value: &str) -> (String, usize) {
    let mut rest = text;
    let mut new = String::new();
    let mut count = 0;
    while let Some(at) = rest.find(open) {
        let start = at + open.len();
        new.push_str(&rest[..start]);
        new.push_str(value);
        let end = rest[start..].find(close).map_or(rest.len(), |e| start + e);
        rest = &rest[end..];
        count += 1;
    }
    new.push_str(rest);
    (new, count)
}

/// `package` with every `{name}="…"` attribute and `<{name}>…</{name}>` / `<{name} type="…">…`
/// property element in its XML parts set to `value`, and how many values were replaced.
fn with_attr_set(package: &[u8], name: &str, value: &str) -> (Vec<u8>, usize) {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut count = 0;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut body).unwrap();
        if f.name().unwrap().ends_with(".xml")
            && let Ok(text) = String::from_utf8(body.clone())
        {
            let (text, a) = replace_values(&text, &format!(" {name}=\""), '"', value);
            let (text, b) = replace_values(&text, &format!("<{name}>"), '<', value);
            let (text, c) = replace_values(&text, &format!("<{name} type=\"unit\">"), '<', value);
            let (text, d) = replace_values(&text, &format!("<{name} type=\"double\">"), '<', value);
            count += a + b + c + d;
            body = text.into_bytes();
        }
        out.start_file(f.name().unwrap(), zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, &body).unwrap();
    }
    (out.finish().unwrap().into_inner(), count)
}

/// Non-finite numbers in an IDML package never reach the model: the imported document saves
/// and reopens. Every listed name occurs in the exported sample, so each case really rewrites
/// values; names the sample lacks (feather `Width`, gradient start/length) go through `El::num`,
/// covered in `xml.rs`.
#[test]
fn idml_non_finite_numbers_import_to_a_document_that_reopens() {
    let package = designcraft_idml::export_idml(&crate::sample::magazine());
    let attrs = [
        "StrokeWeight",
        "MiterLimit",
        "Angle",
        "FirstBaselineOffset",
        "MinimumFirstBaselineOffset",
        "SpaceBefore",
        "SpaceAfter",
        "LeftIndent",
        "RightIndent",
        "FirstLineIndent",
        "PointSize",
        "Tracking",
        "Leading",
        "FillTint",
        "StrokeTint",
        "GapTint",
        "Position",
        "BaselineShift",
        "Skew",
    ];
    let mut failures = Vec::new();
    for attr in attrs {
        for value in ["NaN", "inf", "-inf"] {
            let (bytes, replaced) = with_attr_set(&package, attr, value);
            if replaced == 0 {
                failures.push(format!("{attr}: not present in the exported package"));
                continue;
            }
            let doc = match designcraft_idml::import_idml(&bytes) {
                Ok(doc) => doc,
                Err(e) => {
                    failures.push(format!("{attr}={value}: import failed: {e}"));
                    continue;
                }
            };
            match designcraft_format::save(&doc).map(|saved| designcraft_format::load(&saved)) {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => failures.push(format!("{attr}={value}: saved but load failed: {e}")),
                Err(e) => failures.push(format!("{attr}={value}: save failed: {e}")),
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn alternate_layouts_round_trip_through_idml() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.execute("layout.createAlternate", &json!({"name": "Tablet H", "width": 1024, "height": 768, "fromName": "Print"})).unwrap();
    s.execute("layout.section", &json!({"page": 4, "startNumber": 9})).unwrap();
    let names = |d: &designcraft_doc::Document| d.layouts().into_iter().map(|l| (l.name, l.start, l.end)).collect::<Vec<_>>();
    let before = names(&s.doc().unwrap().doc);
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
    assert_eq!(names(&back), before);
    // A document without alternate layouts writes none.
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
    assert!(back.sections.iter().all(|x| x.layout.is_none()));
}

/// A packed IDML whose rectangle has a feather and a satin opens with both, and both survive
/// Save a Copy to IDML and opening that copy (#3760).
#[test]
fn feather_and_satin_on_one_item_survive_open_save_a_copy_and_reopen() {
    use std::io::Write;
    let designmap = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
<Spread Self="sp1" ItemTransform="1 0 0 1 0 0"><Page Self="p1" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
<Rectangle Self="r1" ItemTransform="1 0 0 1 0 0">
<Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
<PathPointType Anchor="20 20"/><PathPointType Anchor="20 120"/><PathPointType Anchor="120 120"/><PathPointType Anchor="120 20"/>
</PathPointArray></GeometryPathType></PathGeometry></Properties>
<TransparencySetting>
<FeatherSetting Mode="Standard" Width="6" ChokeAmount="10" CornerType="Rounded"/>
<SatinSetting Applied="true" Size="15" Distance="9" InvertEffect="true"/>
</TransparencySetting>
</Rectangle>
</Spread>
</Document>"#;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(b"application/vnd.adobe.indesign-idml-package").unwrap();
    w.start_file("designmap.xml", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(designmap.as_bytes()).unwrap();
    let package = w.finish().unwrap().into_inner();

    let dir = std::env::temp_dir().join(format!("dc-idml-effects-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let packed = dir.join("Effects.idml");
    std::fs::write(&packed, package).unwrap();
    let copy = dir.join("Effects copy.idml");
    let effects = |s: &Session| s.doc().unwrap().doc.spreads[0].items[0].effects.clone();

    let mut s = Session::new();
    s.execute("file.open", &json!({"path": packed.to_str().unwrap()})).unwrap();
    let opened = effects(&s);
    assert!(opened.feather > 0.0 && opened.satin.on && opened.satin.invert, "{opened:?}");
    s.execute("file.saveACopy", &json!({"path": copy.to_str().unwrap()})).unwrap();

    let mut t = Session::new();
    t.execute("file.open", &json!({"path": copy.to_str().unwrap()})).unwrap();
    assert_eq!(effects(&t), opened, "the copy reopens with the feather and the satin");
    let _ = std::fs::remove_dir_all(dir);
}
