use std::sync::Arc;

use designcraft_doc::{CharAttrs, Content, Item, LayerId, ParaAttrs, ParaFormat, ParagraphStyle, Shape, SpreadRef};

use super::*;

fn fixture(text: &str) -> (Document, ItemId, StoryId) {
    let mut doc = Document::new(&Default::default());
    let layer = doc.layers[0].id;
    let (frame, story) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 60.0, 300.0, 400.0), layer, text, ParaFormat::default()).unwrap();
    (doc, frame, story)
}

#[test]
fn graphic_display_separates_pixels_drawing_and_rectangular_frame_clip() {
    use designcraft_doc::{Asset, AssetId, Fitting, Graphic};
    let (mut doc, id, _) = fixture("replaced by synthetic graphic");
    let asset = AssetId(42);
    doc.assets.insert(asset, Arc::new(Asset { id: asset, name: "synthetic.png".into(), pixels: Some((960, 720)), ..Default::default() }));
    let item = doc.item_mut(id).unwrap();
    item.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 382.677, 195.0));
    item.xf = Affine::translate((10.0, 20.0));
    item.content = Content::Graphic(Graphic {
        layer_options: None,
        asset,
        size: (960.0, 720.0),
        xf: Affine::translate((0.0, -46.0)) * Affine::scale(382.677 / 960.0),
        clip: None,
        auto_fit: Fitting::FillProportionally,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
    });
    let before = doc.clone();
    let report = extract(&doc, &HashMap::new()).unwrap();
    let display = report.pages[0].elements[0].graphic_display.as_ref().unwrap();
    assert_eq!(display.source_asset_pixels, Some([960, 720]));
    assert_eq!(display.pdf_embedded_pixels, None);
    assert!((display.drawn_bounds_pt[3] - display.drawn_bounds_pt[1] - 287.00775).abs() < 0.001);
    let visible = display.visible_bounds_pt.unwrap();
    assert!((visible[3] - visible[1] - 195.0).abs() < 0.001);
    assert_eq!(display.status, "measured_rectangular_frame_clip");
    assert_eq!(doc, before);
    doc.item_mut(id).unwrap().shape = Shape::Oval;
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert_eq!(report.pages[0].elements[0].graphic_display.as_ref().unwrap().status, "unmeasured");
    assert!(report.pages[0].elements[0].graphic_display.as_ref().unwrap().visible_bounds_pt.is_none());
}

#[test]
fn inherited_header_text_and_document_override_keep_separate_origins() {
    let mut doc = Document::new(&designcraft_doc::build::NewDocument { facing_pages: false, ..Default::default() });
    let layer = doc.layers[0].id;
    let parent_id = doc.add_parent("A", "Header", 1, 0.0, doc.spreads[0].pages[0].margins);
    let parent_index = doc.parent_index(parent_id).unwrap();
    doc.apply_parent(&[0], Some(parent_id)).unwrap();
    let (header, _) =
        doc.add_text_frame(SpreadRef::Parent(parent_index), Rect::new(120.0, 20.0, 220.0, 40.0), layer, "Education", ParaFormat::default()).unwrap();
    Arc::make_mut(&mut doc.parents[parent_index]).pages[0].x = 100.0;
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert_eq!(report.pages[0].parent_text[0].bounds_pt, [20.0, 20.0, 120.0, 40.0]);
    assert_eq!(report.pages[0].parent_text[0].text_excerpt, "Education");
    assert_eq!(report.pages[0].parent_text[0].source_scope, "parent_page");
    let (current, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 20.0, 120.0, 40.0), layer, "General", ParaFormat::default()).unwrap();
    doc.item_mut(current).unwrap().overrides = Some(header);
    Arc::make_mut(&mut doc.spreads[0]).pages[0].overridden.push(header);
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert!(report.pages[0].parent_text.is_empty());
    assert_eq!(report.pages[0].elements.iter().find(|e| e.item_id == current).unwrap().overrides_parent_item_id, Some(header));
}

#[test]
fn line_measurements_keep_composition_ranges_and_widths() {
    let (doc, _, _) = fixture("One line\nA second longer line");
    let mut report = extract(&doc, &HashMap::new()).unwrap();
    report.measure(&doc, &designcraft_compose::Cache::new(), &[], Vec::new()).unwrap();
    let rendered = report.pages[0].elements[0].rendered.as_ref().unwrap();
    assert!(rendered.lines_complete);
    assert_eq!(rendered.lines.len(), rendered.line_count);
    assert!(rendered.lines.len() >= 2);
    assert!(rendered.lines[0].bounds_pt[2] - rendered.lines[0].bounds_pt[0] < rendered.lines[1].bounds_pt[2] - rendered.lines[1].bounds_pt[0]);
    assert!(rendered.lines.windows(2).all(|l| l[0].source_range.end <= l[1].source_range.start));
}

#[test]
fn separator_evidence_keeps_zero_area_rules_and_rejects_diagonals_and_frame_borders() {
    use designcraft_doc::{Fill, Stroke};
    use designcraft_geom::{Point, shapes};
    let mut doc = Document::new(&Default::default());
    let layer = doc.layers[0].id;
    for (id, a, b, stroke) in [
        (80_001, Point::new(10.0, 20.0), Point::new(110.0, 20.0), true),
        (80_002, Point::new(120.0, 20.0), Point::new(120.0, 120.0), true),
        (80_003, Point::new(150.0, 20.0), Point::new(250.0, 120.0), true),
        (80_004, Point::new(10.0, 150.0), Point::new(110.0, 150.0), false),
    ] {
        let mut item = Item::new(ItemId(id), layer, Shape::GraphicLine, shapes::line(a, b));
        if stroke {
            item.stroke = Stroke { weight: 2.0, ..Default::default() };
        }
        Arc::make_mut(&mut doc.spreads[0]).items.push(Arc::new(item));
    }
    let mut band = Item::new(ItemId(80_005), layer, Shape::Rectangle, shapes::rectangle(Rect::new(10.0, 180.0, 110.0, 181.0)));
    band.fill = Fill { swatch: designcraft_color::swatch::BLACK.into(), ..Fill::none() };
    Arc::make_mut(&mut doc.spreads[0]).items.push(Arc::new(band));
    let mut border = Item::new(ItemId(80_006), layer, Shape::Rectangle, shapes::rectangle(Rect::new(10.0, 220.0, 110.0, 280.0)));
    border.stroke = Stroke::default();
    Arc::make_mut(&mut doc.spreads[0]).items.push(Arc::new(border));
    let before = doc.clone();
    let report = extract(&doc, &HashMap::new()).unwrap();
    let elements = &report.pages[0].elements;
    let horizontal = elements.iter().find(|e| e.item_id == ItemId(80_001)).unwrap();
    assert_eq!(horizontal.bounds_pt, [10.0, 20.0, 110.0, 20.0]);
    assert_eq!(horizontal.separator.as_ref().unwrap().paint_bounds_pt, [9.0, 19.0, 111.0, 21.0]);
    assert_eq!(horizontal.separator.as_ref().unwrap().orientation, "horizontal");
    assert_eq!(elements.iter().find(|e| e.item_id == ItemId(80_002)).unwrap().separator.as_ref().unwrap().orientation, "vertical");
    assert_eq!(elements.iter().filter(|e| e.separator.is_some()).count(), 3);
    let border = elements.iter().find(|e| e.item_id == ItemId(80_006)).unwrap();
    assert!(border.separator.is_none(), "a box border is not one standalone divider");
    assert_eq!(border.border_edges.len(), 4);
    assert!(border.border_edges.iter().all(|e| e.source == "rectangular_frame_border" && e.edge.is_some()));
    assert!(!elements.iter().any(|e| e.item_id == ItemId(80_004)));
    assert_eq!(doc, before);
    doc.item_mut(ItemId(80_006)).unwrap().path.subpaths[0].anchors[0].h_out.y += 10.0;
    let curved = extract(&doc, &HashMap::new()).unwrap();
    assert!(curved.pages[0].elements.iter().find(|e| e.item_id == ItemId(80_006)).unwrap().border_edges.is_empty());
}

#[test]
fn inherited_parent_rules_use_displayed_page_coordinates_and_respect_overrides() {
    let mut doc = Document::new(&designcraft_doc::build::NewDocument { facing_pages: false, ..Default::default() });
    let (frame, _) = doc
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(50.0, 60.0, 300.0, 400.0),
            doc.layers[0].id,
            "Parent rule beside document text",
            ParaFormat::default(),
        )
        .unwrap();
    let margins = doc.spreads[0].pages[0].margins;
    let parent_id = doc.add_parent("A", "Rules", 1, 0.0, margins);
    let parent_index = doc.parent_index(parent_id).unwrap();
    doc.apply_parent(&[0], Some(parent_id)).unwrap();
    let layer = doc.layers[0].id;
    let mut rule = Item::new(
        ItemId(80_007),
        layer,
        Shape::GraphicLine,
        designcraft_geom::shapes::line(designcraft_geom::Point::new(120.0, 20.0), designcraft_geom::Point::new(220.0, 20.0)),
    );
    rule.stroke = designcraft_doc::Stroke::default();
    let parent = Arc::make_mut(&mut doc.parents[parent_index]);
    parent.pages[0].x = 100.0;
    parent.items.push(Arc::new(rule));
    Arc::make_mut(&mut doc.spreads[0]).pages[0].x = 10.0;
    let before = doc.clone();
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert_eq!(report.pages[0].elements.len(), 1);
    assert_eq!(report.pages[0].elements[0].item_id, frame);
    let observed = &report.pages[0].parent_separators[0];
    assert_eq!(observed.item_id, ItemId(80_007));
    assert_eq!(observed.source_scope, "parent_page");
    assert_eq!(observed.geometry.centerline_pt, [[20.0, 20.0], [120.0, 20.0]]);
    assert_eq!(doc, before);
    Arc::make_mut(&mut doc.spreads[0]).pages[0].overridden.push(ItemId(80_007));
    assert!(extract(&doc, &HashMap::new()).unwrap().pages[0].parent_separators.is_empty());
    let page = &mut Arc::make_mut(&mut doc.spreads[0]).pages[0];
    page.overridden.clear();
    page.show_parent_items = false;
    assert!(extract(&doc, &HashMap::new()).unwrap().pages[0].parent_separators.is_empty());
}

#[test]
fn glyph_ink_measurements_use_page_local_group_transforms_and_not_frame_edges() {
    let (mut doc, frame, _) = fixture("HH");
    let mut first = extract(&doc, &HashMap::new()).unwrap();
    first.measure(&doc, &designcraft_compose::Cache::new(), &[], Vec::new()).unwrap();
    let original = first.pages[0].elements.iter().find(|e| e.item_id == frame).unwrap().rendered.as_ref().unwrap();
    assert!(original.glyph_ink_bounds_complete);
    assert_eq!(original.glyph_ink_bounds_pt.len(), 2);
    let glyph = original.glyph_ink_bounds_pt[0];
    assert!(glyph[2] > glyph[0] && glyph[3] > glyph[1]);
    assert!(glyph[2] - glyph[0] < 50.0, "ink is a letter, not the 250pt frame");
    let spread = Arc::make_mut(&mut doc.spreads[0]);
    let child = spread.items.pop().unwrap();
    let mut group = Item::new(ItemId(90_001), child.layer, Shape::Group, Default::default());
    group.xf = Affine::translate((20.0, 30.0));
    group.content = Content::Group { items: vec![child] };
    spread.items.push(Arc::new(group));
    spread.pages[0].x = 10.0;
    let mut shifted = extract(&doc, &HashMap::new()).unwrap();
    shifted.measure(&doc, &designcraft_compose::Cache::new(), &[], Vec::new()).unwrap();
    let moved = shifted.pages[0].elements[0].rendered.as_ref().unwrap().glyph_ink_bounds_pt[0];
    for index in 0..4 {
        assert!((moved[index] - glyph[index] - if index % 2 == 0 { 10.0 } else { 30.0 }).abs() < 1e-6);
    }
}

#[test]
fn page_addresses_distinguish_document_indices_spreads_and_local_coordinates() {
    let doc = Document::new(&designcraft_doc::build::NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert_eq!(report.pages.len(), 3);
    for (index, page) in report.pages.iter().enumerate() {
        let (spread, within) = doc.page_loc(index).unwrap();
        assert_eq!(page.page_number, index + 1);
        assert_eq!(page.page_address.document_page_index_0based, index);
        assert_eq!(page.page_address.spread_index_0based, spread);
        assert_eq!(page.page_address.page_index_in_spread_0based, within);
        assert_eq!(page.page_address.origin_in_spread_pt, [doc.page(index).unwrap().x, 0.0]);
        assert_eq!(page.page_address.document_page_label, doc.page_name(index));
    }
    assert_ne!(report.pages[1].page_address.origin_in_spread_pt, report.pages[2].page_address.origin_in_spread_pt);
}

#[test]
fn resolves_inherited_styles_and_overrides_with_utf8_evidence() {
    let (mut doc, frame, story) = fixture("한글 제목\n기사 본문");
    let styles = doc.styles_mut();
    styles.paragraph.push(ParagraphStyle {
        name: "본문 기반".into(),
        based_on: None,
        next_style: None,
        shortcut: String::new(),
        para: ParaAttrs { first_line_indent: Some(7.0), ..Default::default() },
        chars: CharAttrs { font_family: Some("Missing Test Font".into()), size: Some(9.0), ..Default::default() },
    });
    styles.paragraph.push(ParagraphStyle {
        name: "사회면 본문".into(),
        based_on: Some("본문 기반".into()),
        next_style: None,
        shortcut: String::new(),
        para: ParaAttrs::default(),
        chars: CharAttrs::default(),
    });
    let text = doc.story_mut(story).unwrap();
    for para in &mut text.paras {
        para.style = "사회면 본문".into();
    }
    text.format_chars(0..6, |f| f.over.size = Some(18.0));
    let before = doc.clone();
    let report = extract(&doc, &HashMap::from([("uStory".into(), story)])).unwrap();
    assert_eq!(doc, before, "extraction must not mutate source data");
    let observed = &report.stories[0];
    assert_eq!(observed.idml_self.as_deref(), Some("uStory"));
    assert_eq!(observed.frame_ids, vec![frame]);
    assert_eq!(observed.spans[0].range, 0..6);
    assert_eq!(observed.spans[0].format.font_size_pt, 18.0);
    assert_eq!(observed.spans[0].format.first_line_indent_pt, 7.0);
    assert!(observed.spans[0].has_character_overrides);
    assert_eq!(observed.spans[1].format.font_size_pt, 9.0);
    assert_eq!(report.candidates.len(), 2);
    for c in &report.candidates {
        assert_eq!(c.kind, "observed_format");
        assert_eq!(c.scope, "uploaded_document");
        assert!(c.strength.is_none());
        for evidence in &c.evidence {
            assert!(doc.story(evidence.story_id).unwrap().text.get(evidence.range.clone()).is_some());
        }
    }
}

#[test]
fn source_fonts_survive_substitution_and_measurements_are_separate() {
    let (mut doc, _, story) = fixture("A headline");
    doc.story_mut(story).unwrap().format_chars(0..10, |f| f.over.font_family = Some("Missing Analysis Test Font".into()));
    let mut report = extract(&doc, &HashMap::new()).unwrap();
    let replacements = crate::fonts::replace_missing(&mut doc, "Source Serif 4").unwrap();
    let substitutions = replacements.into_iter().map(|source| (source, "Source Serif 4".into())).collect::<Vec<_>>();
    report.measure(&doc, &designcraft_compose::Cache::new(), &substitutions, vec!["test warning".into()]).unwrap();
    assert_eq!(report.stories[0].spans[0].format.font_family, "Missing Analysis Test Font");
    assert_eq!(report.fonts[0].substituted_with.as_deref(), Some("Source Serif 4"));
    assert!(!report.fonts[0].family_available);
    assert!(report.pages[0].elements[0].rendered.as_ref().unwrap().line_count > 0);
    assert_eq!(report.stories[0].rendered_overset_characters, Some(0));
    assert_eq!(report.warnings, ["test warning"]);
}

#[test]
fn threaded_frames_share_source_evidence_and_report_overset() {
    let (mut doc, first, story) = fixture(&"A long body with spaces. ".repeat(100));
    doc.item_mut(first).unwrap().path = designcraft_geom::shapes::rectangle(Rect::new(50.0, 60.0, 150.0, 90.0));
    let (second, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(160.0, 60.0, 260.0, 90.0), doc.layers[0].id, "", Default::default()).unwrap();
    doc.thread(first, second).unwrap();
    let mut report = extract(&doc, &HashMap::new()).unwrap();
    assert_eq!(report.stories.len(), 1);
    assert_eq!(report.stories[0].frame_ids, [first, second]);
    assert_eq!(report.candidates[0].observed_spans, 1);
    report.measure(&doc, &designcraft_compose::Cache::new(), &[], Vec::new()).unwrap();
    let start = report.stories[0].rendered_overset_start.unwrap();
    assert_eq!(report.stories[0].rendered_overset_characters, Some(doc.story(story).unwrap().text[start..].chars().count()));
    assert!(report.stories[0].rendered_overset_characters.unwrap() > 0);
    let ranges: Vec<_> = report.pages[0].elements.iter().map(|e| e.rendered.as_ref().unwrap().story_range.clone()).collect();
    assert_eq!(ranges[0].end, ranges[1].start);
}

#[test]
fn nested_group_transform_and_page_offset_match_evidence_bounds() {
    let (mut doc, frame, _) = fixture("group text");
    let spread = Arc::make_mut(&mut doc.spreads[0]);
    let child = spread.items.pop().unwrap();
    let mut group = Item::new(ItemId(90_000), child.layer, Shape::Group, Default::default());
    group.xf = Affine::translate((20.0, 30.0));
    group.content = Content::Group { items: vec![child] };
    spread.items.push(Arc::new(group));
    spread.pages[0].x = 10.0;
    let report = extract(&doc, &HashMap::new()).unwrap();
    let element = &report.pages[0].elements[0];
    assert_eq!(element.item_id, frame);
    assert_eq!(element.group_id, Some(ItemId(90_000)));
    assert_eq!(element.bounds_pt, [60.0, 90.0, 310.0, 430.0]);
}

#[test]
fn ignores_nonprinting_hidden_and_pasteboard_text_and_unused_styles() {
    let (mut doc, _, _) = fixture("hidden");
    Arc::make_mut(&mut Arc::make_mut(&mut doc.spreads[0]).items[0]).hidden = true;
    let layer = doc.layers[0].id;
    doc.add_text_frame(SpreadRef::Doc(0), Rect::new(10_000.0, 0.0, 10_100.0, 100.0), layer, "pasteboard", Default::default()).unwrap();
    let (nonprinting, _) =
        doc.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), layer, "nonprinting", Default::default()).unwrap();
    doc.item_mut(nonprinting).unwrap().nonprinting = true;
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert!(report.stories.is_empty());
    assert!(report.candidates.is_empty());
    assert!(report.pages[0].elements.is_empty());
}

#[test]
fn bounds_excerpts_and_examples_without_losing_observation_counts() {
    let long_text = format!("{}\n{}", "한".repeat(600), ["문단"; 12].join("\n"));
    let (doc, _, _) = fixture(&long_text);
    let report = extract(&doc, &HashMap::new()).unwrap();
    assert_eq!(report.stories[0].text_excerpt.chars().count(), MAX_EXCERPT_CHARS);
    assert!(report.stories[0].text_excerpt_truncated);
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(report.candidates[0].observed_spans, 13);
    assert_eq!(report.candidates[0].evidence.len(), MAX_EXAMPLES);
    assert!(report.candidates[0].evidence_truncated);
    let first = report.to_json().unwrap();
    assert_eq!(first, extract(&doc, &HashMap::new()).unwrap().to_json().unwrap());
}

#[test]
fn rejects_nonfinite_geometry_and_malformed_runs_without_panicking() {
    let (mut doc, _, story) = fixture("한글");
    doc.story_mut(story).unwrap().chars[0].len = usize::MAX;
    assert!(extract(&doc, &HashMap::new()).is_err());
    let (mut doc, _, _) = fixture("text");
    Arc::make_mut(&mut Arc::make_mut(&mut doc.spreads[0]).items[0]).xf = Affine::scale(f64::NAN);
    assert!(extract(&doc, &HashMap::new()).is_err());
}

#[test]
fn rejects_excessive_nesting_and_text() {
    let (mut doc, _, story) = fixture("text");
    doc.story_mut(story).unwrap().text = "x".repeat(MAX_TEXT_BYTES + 1);
    assert!(extract(&doc, &HashMap::new()).is_err());
    let (mut doc, _, _) = fixture("deep");
    let spread = Arc::make_mut(&mut doc.spreads[0]);
    let mut child = spread.items.pop().unwrap();
    for i in 0..65 {
        let mut group = Item::new(ItemId(80_000 + i), LayerId(1), Shape::Group, Default::default());
        group.layer = doc.layers[0].id;
        group.content = Content::Group { items: vec![child] };
        child = Arc::new(group);
    }
    spread.items.push(child);
    assert!(extract(&doc, &HashMap::new()).is_err());
}

#[test]
fn layout_evidence_keeps_group_locks_and_wrap_without_inferring_permissions() {
    let (mut doc, _, _) = fixture("Grouped body");
    let spread = Arc::make_mut(&mut doc.spreads[0]);
    let child = spread.items.pop().unwrap();
    let mut group = Item::new(ItemId(90_001), child.layer, Shape::Group, Default::default());
    group.locked = true;
    group.wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    group.content = Content::Group { items: vec![child] };
    spread.items.push(Arc::new(group));
    let before = doc.clone();
    let report = extract(&doc, &HashMap::new()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&report.to_json().unwrap()).unwrap();
    let layout = &json["pages"][0]["elements"][0]["layout"];
    assert_eq!(json["layout_evidence_version"], 1);
    assert_eq!(layout["ancestor_locked"], true);
    assert_eq!(layout["ancestor_wrap_present"], true);
    assert_eq!(layout["item_locked"], false);
    assert_eq!(layout["text_wrap"]["mode"], "none");
    assert_eq!(doc, before);
}

#[test]
fn layout_evidence_preserves_asset_crop_transform_and_rejects_nonfinite_wrap() {
    use designcraft_doc::{Asset, AssetId, Fitting, Graphic};
    let (mut doc, frame, _) = fixture("replace frame with graphic");
    let asset = AssetId(42);
    doc.assets.insert(asset, Arc::new(Asset { id: asset, name: "photo.jpg".into(), link: Some("old/Links/photo.jpg".into()), ..Default::default() }));
    let item = doc.item_mut(frame).unwrap();
    item.content = Content::Graphic(Graphic {
        layer_options: None,
        asset,
        size: (640.0, 480.0),
        xf: Affine::translate((-12.0, -7.0)),
        clip: None,
        auto_fit: Fitting::FillProportionally,
        fit_align: 4,
        crop: [1.0, 2.0, 3.0, 4.0],
        wrap: Default::default(),
        fill: Default::default(),
    });
    item.wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    item.wrap.offsets = [5.0; 4];
    let json: serde_json::Value = serde_json::from_slice(&extract(&doc, &HashMap::new()).unwrap().to_json().unwrap()).unwrap();
    let element = &json["pages"][0]["elements"][0];
    assert_eq!(element["asset_available"], false);
    assert_eq!(element["layout"]["graphic"]["source_link"], "old/Links/photo.jpg");
    assert_eq!(element["layout"]["graphic"]["crop_amounts_pt"], serde_json::json!([1.0, 2.0, 3.0, 4.0]));
    assert_eq!(element["layout"]["graphic"]["graphic_to_frame_transform"], serde_json::json!([1.0, 0.0, 0.0, 1.0, -12.0, -7.0]));
    assert_eq!(element["layout"]["text_wrap"]["offsets_pt"], serde_json::json!([5.0, 5.0, 5.0, 5.0]));
    doc.item_mut(frame).unwrap().wrap.offsets[0] = f64::NAN;
    assert!(extract(&doc, &HashMap::new()).is_err());
}
