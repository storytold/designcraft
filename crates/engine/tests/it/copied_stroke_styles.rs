//! Content that comes from another document (pages moved or copied, objects and text pasted) brings
//! the document's stroke styles it is drawn with (#4728).

use designcraft_doc::{
    AltStrokes, AnchorPosition, AnchoredObject, Cell, CellStroke, CellStrokeAttrs, Document, Item, ItemId, LayerId, ObjectStyle, ParaFormat,
    ParagraphStyle, Rule, Shape, SpreadRef, StoryId, Stroke, StrokeType, Table, TableStyle,
};
use designcraft_engine::Session;
use designcraft_geom::{Rect, shapes};
use serde_json::json;

/// The ways content comes from the first open document into the second.
#[derive(Clone, Copy, Debug)]
enum Route {
    Move,
    Copy,
    Paste,
}

const ROUTES: [Route; 3] = [Route::Move, Route::Copy, Route::Paste];

fn new_doc(s: &mut Session, pages: usize) {
    s.execute("file.new", &json!({"pages": pages, "facingPages": false})).unwrap();
}

fn stripes(s: &mut Session, name: &str, bands: serde_json::Value) {
    s.execute("strokeStyle.new", &json!({"name": name, "type": "stripes", "bands": bands})).unwrap();
}

fn named(name: &str) -> StrokeType {
    StrokeType::Style { name: name.into() }
}

/// A frame on the first page of the active document, stroked with "Rails".
fn frame(s: &mut Session, through_object_style: bool) -> ItemId {
    let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let rails = json!({"kind": "style", "name": "Rails"});
    if through_object_style {
        s.execute("style.object.create", &json!({"name": "Track", "stroke": {"swatch": "[Black]", "weight": 6, "type": rails}})).unwrap();
        s.execute("style.object.apply", &json!({"name": "Track", "ids": [id]})).unwrap();
    } else {
        s.execute("object.stroke", &json!({"ids": [id], "swatch": "[Black]", "weight": 6, "type": rails})).unwrap();
    }
    ItemId(id)
}

/// Takes the first page of document 0, or the objects `ids` on it, into document 1, which is active afterwards.
fn bring(s: &mut Session, route: Route, ids: &[ItemId]) {
    s.set_active(0);
    match route {
        Route::Move => {
            s.execute("layout.pages.moveToDocument", &json!({"pages": [0], "document": 1})).unwrap();
            s.set_active(1);
        }
        Route::Copy => {
            s.set_active(1);
            s.execute("layout.pages.copyFromDocument", &json!({"pages": [0], "document": 0})).unwrap();
        }
        Route::Paste => {
            s.execute("selection.set", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
            s.execute("edit.copy", &json!({})).unwrap();
            s.set_active(1);
            s.execute("edit.paste", &json!({})).unwrap();
        }
    }
}

fn doc(s: &Session) -> &Document {
    &s.doc().unwrap().doc
}

fn stroke_style_names(d: &Document) -> Vec<&str> {
    let mut names: Vec<&str> = d.stroke_styles.iter().map(|x| x.name.as_str()).collect();
    names.sort_unstable();
    names
}

/// The one object of `d` stroked with "Rails", as its stroke draws.
fn rails_drawn(d: &Document) -> StrokeType {
    let mut items = d.spreads.iter().flat_map(|sp| &sp.items).filter(|it| it.stroke.kind == named("Rails"));
    let it = items.next().expect("the frame came with its stroke");
    assert!(items.next().is_none());
    d.stroke_kind(&it.stroke.kind)
}

/// A frame stroked with a custom stroke style, directly or through its object style, draws in the other
/// document as it did in its own. A stroke style it does not use stays behind, and undo takes everything back.
#[test]
fn a_copied_frame_brings_the_stroke_style_it_is_drawn_with() {
    let mut wrong = Vec::new();
    for route in ROUTES {
        for through_object_style in [false, true] {
            let case = format!("{route:?}, through an object style: {through_object_style}");
            let mut s = Session::new();
            new_doc(&mut s, 2);
            stripes(&mut s, "Unused", json!([[0, 0.5]]));
            stripes(&mut s, "Rails", json!([[0, 0.3], [0.7, 0.3]]));
            let id = frame(&mut s, through_object_style);
            let drawn = rails_drawn(doc(&s));
            assert_ne!(drawn, StrokeType::Solid);
            new_doc(&mut s, 1);
            let before = doc(&s).clone();

            bring(&mut s, route, &[id]);
            // Only the one the frame uses comes, and it draws as in the source.
            if rails_drawn(doc(&s)) != drawn || stroke_style_names(doc(&s)) != ["Rails"] {
                wrong.push(format!("{case}: {:?} with {:?}", rails_drawn(doc(&s)), stroke_style_names(doc(&s))));
            }

            s.execute("edit.undo", &json!({})).unwrap();
            assert!(*doc(&s) == before, "{case}: undo restores the document");
        }
    }
    assert!(wrong.is_empty(), "the stroke style did not come along: {wrong:#?}");
}

/// A stroke style the other document has under the same name keeps its definition, as its styles and named
/// swatches do, and is not added twice.
#[test]
fn a_stroke_style_of_the_same_name_keeps_its_definition() {
    for route in ROUTES {
        let mut s = Session::new();
        new_doc(&mut s, 2);
        stripes(&mut s, "Rails", json!([[0, 0.3], [0.7, 0.3]]));
        let id = frame(&mut s, false);
        new_doc(&mut s, 1);
        stripes(&mut s, "Rails", json!([[0, 0.5]]));
        let mine = doc(&s).stroke_styles.clone();

        bring(&mut s, route, &[id]);
        assert_eq!(doc(&s).stroke_styles, mine, "{route:?}");
        assert_eq!(rails_drawn(doc(&s)), mine[0].kind, "{route:?}: the frame draws with this document's");
    }
}

fn cell_stroke(name: &str) -> CellStroke {
    CellStroke { kind: named(name), ..CellStroke::default() }
}

fn stroked(name: &str) -> Item {
    let mut it = Item::new(ItemId(0), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 20.0)));
    it.stroke = Stroke { swatch: "[Black]".into(), weight: 2.0, kind: named(name), ..Stroke::default() };
    it
}

/// Puts a text frame on the first page whose text names a stroke style in every place text and tables can, and
/// returns it with those names.
fn text_naming_stroke_styles(s: &mut Session) -> (ItemId, StoryId, Vec<&'static str>) {
    let mut names = vec![
        "Above", "Below", "Box", "Styled", "Table", "Side", "Row", "Column", "Cell", "Diagonal", "InCell", "Region", "Anchored", "Member", "Note",
    ];
    for name in &names {
        stripes(s, name, json!([[0, 0.3], [0.7, 0.3]]));
    }
    stripes(s, "Unused", json!([[0, 0.3], [0.7, 0.3]]));
    let ids = s
        .edit(|d, _| {
            d.styles_mut().paragraph.push(ParagraphStyle {
                name: "Ruled".into(),
                based_on: None,
                next_style: None,
                para: designcraft_doc::ParaAttrs {
                    rule_above: Some(Rule { on: true, kind: named("Styled"), ..Rule::default() }),
                    ..Default::default()
                },
                chars: Default::default(),
                shortcut: String::new(),
            });
            let mut framed = TableStyle { name: "Framed".into(), ..TableStyle::default() };
            framed.borders[0] = CellStrokeAttrs { weight: Some(1.0), kind: Some(named("Region")), ..CellStrokeAttrs::default() };
            d.styles_mut().table.push(framed);

            let mut para = ParaFormat { style: "Ruled".into(), ..ParaFormat::default() };
            para.para.rule_above = Some(Rule { on: true, kind: named("Above"), ..Rule::default() });
            para.para.rule_below = Some(Rule { on: true, kind: named("Below"), ..Rule::default() });
            para.para.border_type = Some(named("Box"));
            let (frame, story) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 500.0, 500.0), LayerId(1), "ab", para)?;

            let mut table = Table::new(d.alloc(), 2, 2, 0, 0, 200.0);
            table.style = "Framed".into();
            table.options.border = cell_stroke("Table");
            table.options.borders[1] = Some(cell_stroke("Side"));
            table.options.row_strokes = Some(AltStrokes { first_stroke: cell_stroke("Row"), ..AltStrokes::default() });
            table.options.column_strokes = Some(AltStrokes { next_stroke: cell_stroke("Column"), ..AltStrokes::default() });
            let mut inner = ParaFormat::default();
            inner.para.rule_below = Some(Rule { on: true, kind: named("InCell"), ..Rule::default() });
            table.cells[0] = Cell::with_text("cell", inner);
            table.cells[0].strokes[2] = cell_stroke("Cell");
            table.cells[1].diagonal.stroke = cell_stroke("Diagonal");

            let mut group = stroked("Anchored");
            group.id = ItemId(d.alloc());
            let mut member = stroked("Member");
            member.id = ItemId(d.alloc());
            let mut holder = Item::new(ItemId(d.alloc()), LayerId(1), Shape::Rectangle, member.path.clone());
            holder.content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(member)] };

            let mut noted = ParaFormat::default();
            noted.para.rule_above = Some(Rule { on: true, kind: named("Note"), ..Rule::default() });

            let st = d.story_mut(story).unwrap();
            st.insert_object(0, AnchoredObject::new(group, AnchorPosition::default()));
            st.insert_object(0, AnchoredObject::new(holder, AnchorPosition::default()));
            st.insert_note(0, "note", noted).unwrap();
            st.insert_table(1, table);
            Ok((frame, story))
        })
        .unwrap();
    doc(s).check().unwrap();
    names.sort_unstable();
    (ids.0, ids.1, names)
}

/// A paragraph's rules and border, a table's border, alternating strokes, cell edges and diagonals, the objects
/// anchored in text, and the styles that come with the text name stroke styles too.
#[test]
fn copied_text_and_tables_bring_the_stroke_styles_they_name() {
    for route in ROUTES {
        let mut s = Session::new();
        new_doc(&mut s, 2);
        let (id, _, names) = text_naming_stroke_styles(&mut s);
        new_doc(&mut s, 1);
        bring(&mut s, route, &[id]);
        assert_eq!(stroke_style_names(doc(&s)), names, "{route:?}: each one once, without the unused one");
    }
}

/// The same for text copied as text, and for objects pasted into text.
#[test]
fn pasted_text_and_objects_pasted_into_text_bring_their_stroke_styles() {
    for as_text in [true, false] {
        let mut s = Session::new();
        new_doc(&mut s, 1);
        let (id, story, names) = text_naming_stroke_styles(&mut s);
        if as_text {
            let len = doc(&s).story(story).unwrap().len();
            s.execute("text.select", &json!({"story": story.0, "anchor": 0, "focus": len})).unwrap();
        } else {
            s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
        }
        s.execute("edit.copy", &json!({})).unwrap();

        new_doc(&mut s, 1);
        let to = s.execute("frame.create", &json!({"rect": [72, 72, 500, 500], "content": "text", "text": "to"})).unwrap()["story"].clone();
        s.execute("text.select", &json!({"story": to, "anchor": 1, "focus": 1})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(stroke_style_names(doc(&s)), names, "copied as text: {as_text}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(doc(&s).stroke_styles.is_empty(), "copied as text: {as_text}");
    }
}

/// An object style that comes with a page brings its stroke style and its base's, also when the frame using it is
/// stroked otherwise: the next frame that takes the style draws as in the source.
#[test]
fn an_object_style_that_comes_with_a_page_brings_its_stroke_style() {
    for route in [Route::Move, Route::Copy] {
        let mut s = Session::new();
        new_doc(&mut s, 2);
        for name in ["Base", "Rails"] {
            stripes(&mut s, name, json!([[0, 0.3], [0.7, 0.3]]));
        }
        let id = frame(&mut s, true);
        s.edit(|d, _| {
            let stroke = Some(Stroke { kind: named("Base"), ..Stroke::default() });
            d.styles_mut().object.push(ObjectStyle { name: "Under".into(), stroke, ..ObjectStyle::default() });
            let track = d.styles_mut().object.iter_mut().find(|o| o.name == "Track").unwrap();
            track.based_on = Some("Under".into());
            Ok(())
        })
        .unwrap();
        s.execute("object.stroke", &json!({"ids": [id.0], "type": {"kind": "solid"}})).unwrap();
        new_doc(&mut s, 1);
        bring(&mut s, route, &[id]);
        assert!(doc(&s).styles.object_style("Track").is_some());
        assert_eq!(stroke_style_names(doc(&s)), ["Base", "Rails"], "{route:?}");
    }
}
