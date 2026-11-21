use designcraft_doc::{CharAttrs, ParagraphStyle};

use super::*;

#[test]
fn zero_area_stroked_dividers_keep_template_bindings_and_reopen() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    let (spread, _) = s.doc().unwrap().doc.page_loc(2).unwrap();
    let x = s.doc().unwrap().doc.page(2).unwrap().x;
    let line = s.execute("line.create", &json!({"spread": spread, "a": [x + 36.0, 150], "b": [x + 300.0, 150]})).unwrap();
    let id = line["id"].as_u64().unwrap();
    let before = s.doc().unwrap().doc.clone();
    let result = s.execute(COMMAND, &json!({"page": 2, "pageNumber": 23})).unwrap();
    let binding = result["templateBindings"].as_array().unwrap().iter().find(|b| b["sourceItem"] == id).unwrap();
    let bounds = binding["boundsPt"].as_array().unwrap();
    assert_eq!(bounds[1], bounds[3], "a divider keeps its zero geometric height");
    assert_eq!(result["verified"]["reopened"], true);
    assert_eq!(s.doc().unwrap().doc, before);
}

#[test]
fn single_page_template_clears_articles_and_photos_and_keeps_source_unchanged() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    let (spread, _) = s.doc().unwrap().doc.page_loc(2).unwrap();
    let x = s.doc().unwrap().doc.page(2).unwrap().x;
    let fixed = s
        .execute("frame.create", &json!({"spread": spread, "rect": [x + 36.0, 36, x + 250.0, 70], "content": "text", "text": "Section heading"}))
        .unwrap();
    let article = s
        .execute(
            "frame.create",
            &json!({"spread": spread, "rect": [x + 36.0, 100, x + 250.0, 300], "content": "text", "text": "Historic article that must be cleared"}),
        )
        .unwrap();
    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    doc.styles_mut().paragraph.push(ParagraphStyle {
        name: "Template body".into(),
        based_on: None,
        next_style: None,
        shortcut: String::new(),
        para: Default::default(),
        chars: CharAttrs { size: Some(14.0), ..Default::default() },
    });
    doc.story_mut(StoryId(article["story"].as_u64().unwrap())).unwrap().paras[0].style = "Template body".into();
    doc.story_mut(StoryId(article["story"].as_u64().unwrap())).unwrap().chars[0].format.over.tracking = Some(-20.0);
    let png = designcraft_render::Rendered { width: 2, height: 2, pixels: [30, 90, 180, 255].repeat(4) }.to_png();
    s.execute(
        "file.place",
        &json!({"spread": spread, "base64": super::super::file::base64_encode(&png), "name": "fixture.png", "x": x + 300.0, "y": 100, "width": 80}),
    )
    .unwrap();
    let before = s.doc().unwrap().doc.clone();
    let result = s.execute(COMMAND, &json!({"page": 2, "pageNumber": 23, "keepStories": [fixed["story"]]})).unwrap();
    assert_eq!(s.doc().unwrap().doc, before, "export must not edit the source session");
    assert_eq!(result["pageCount"], 1);
    assert_eq!(result["clearedGraphics"], 1);
    let bytes = super::super::file::base64_decode(result["base64"].as_str().unwrap());
    let reopened = designcraft_idml::import_idml(&bytes).unwrap();
    assert_eq!(reopened.page_count(), 1);
    assert_eq!(reopened.page_number(0), 23);
    let text: Vec<_> = reopened.stories.values().map(|s| s.text.as_str()).collect();
    assert!(text.contains(&"Section heading"), "{text:?}");
    assert!(!text.iter().any(|t| t.contains("Historic article")));
    assert!(reopened.assets.is_empty(), "cleared photographs are not retained as unused assets");
    assert!(reopened.styles.paragraph.iter().any(|p| p.name == "Template body" && p.chars.size == Some(14.0)));
    assert!(reopened.stories.values().any(|s| s.text.is_empty() && s.paras.iter().any(|p| p.style == "Template body")));
    assert!(
        reopened
            .stories
            .values()
            .any(|s| s.text.is_empty() && s.paras.iter().any(|p| p.style == "Template body") && s.char_format_at(0).over.tracking == Some(-20.0)),
        "blank article typing format must survive IDML reopen"
    );
}

#[test]
fn refuses_page_isolation_that_would_drop_a_cross_page_frame() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    let (spread, _) = s.doc().unwrap().doc.page_loc(1).unwrap();
    let seam = s.doc().unwrap().doc.page(2).unwrap().x;
    s.execute("frame.create", &json!({"spread": spread, "rect": [seam - 20.0, 50, seam + 40.0, 150], "content": "text", "text": "Shared artwork"}))
        .unwrap();
    let before = s.doc().unwrap().doc.clone();
    let error = s.execute(COMMAND, &json!({"page": 1, "pageNumber": 22})).unwrap_err();
    assert!(error.to_string().contains("geometry"), "{error}");
    assert_eq!(s.doc().unwrap().doc, before);
}

#[test]
fn malformed_template_requests_fail_without_changing_the_document() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    for params in [
        json!({}),
        json!({"page": -1}),
        json!({"page": 1}),
        json!({"page": 0, "pageNumber": 0}),
        json!({"page": 0, "keepStories": [true]}),
        json!({"page": 0, "keepStories": [999999]}),
    ] {
        assert!(s.execute(COMMAND, &params).is_err(), "{params}");
        assert_eq!(s.doc().unwrap().doc, before);
    }
}

#[test]
fn unused_parent_frames_leave_their_story_threads_when_the_parent_is_pruned() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let unused = doc.add_parent("X", "Unused", 1, 12.0, designcraft_doc::page::Margins::uniform(12.0));
    let index = doc.parent_index(unused).unwrap();
    let layer = doc.layers[0].id;
    doc.add_text_frame(
        designcraft_doc::SpreadRef::Parent(index),
        Rect::new(30.0, 30.0, 200.0, 100.0),
        layer,
        "Unused historical parent text",
        Default::default(),
    )
    .unwrap();
    doc.check().unwrap();
    let original = s.doc().unwrap().doc.clone();
    let result = s.execute(COMMAND, &json!({"page": 0, "pageNumber": 1})).unwrap();
    let bytes = super::super::file::base64_decode(result["base64"].as_str().unwrap());
    let template = designcraft_idml::import_idml(&bytes).unwrap();
    template.check().unwrap();
    assert_eq!(template.parents.len(), 1);
    assert!(!template.stories.values().any(|story| story.text.contains("historical parent")));
    assert_eq!(s.doc().unwrap().doc, original);
}

#[test]
fn excessive_nesting_on_a_non_selected_page_is_rejected_before_page_removal() {
    use designcraft_doc::Shape;
    use designcraft_geom::PathData;
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let layer = doc.layers[0].id;
    let mut nested = Arc::new(Item::new(ItemId(10_000), layer, Shape::Rectangle, PathData::default()));
    for index in 1..=65 {
        let mut group = Item::new(ItemId(10_000 + index), layer, Shape::Group, PathData::default());
        group.content = Content::Group { items: vec![nested] };
        nested = Arc::new(group);
    }
    Arc::make_mut(&mut doc.spreads[1]).items.push(nested);
    let original = s.doc().unwrap().doc.clone();
    let error = s.execute(COMMAND, &json!({"page": 0})).unwrap_err();
    assert!(error.to_string().contains("depth budget"), "{error}");
    assert_eq!(s.doc().unwrap().doc, original);
}
