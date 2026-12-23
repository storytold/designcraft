use std::sync::Arc;

use designcraft_color::{Color, Swatch};
use designcraft_doc::{CharAttrs, CharacterStyle, Document, Guide, LayerId, Margins, Orientation, ParaAttrs, ParaFormat, ParagraphStyle, SpreadRef};
use designcraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn style(name: &str, based_on: Option<&str>, size: f64, fill: Option<&str>) -> ParagraphStyle {
    ParagraphStyle {
        name: name.into(),
        based_on: based_on.map(str::to_string),
        next_style: None,
        para: Default::default(),
        chars: CharAttrs { size: Some(size), fill: fill.map(str::to_string), ..Default::default() },
        shortcut: String::new(),
    }
}

fn text_on(d: &Document, page: usize, text: &str) -> Option<designcraft_doc::ItemId> {
    d.spreads
        .iter()
        .flat_map(|sp| sp.items.iter())
        .filter(|it| d.page_of_item(it.id) == Some(page))
        .map(|it| it.id)
        .find(|id| d.item(*id).and_then(|it| it.text_frame()).and_then(|tf| d.story(tf.story)).is_some_and(|st| st.text.starts_with(text)))
}

/// Two documents of single pages, of 3 and 2 pages. The first has, on its second page, text in a style
/// the second lacks and in one the second defines differently, on a layer and under a parent the
/// second lacks.
fn two_documents() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        d.swatches.push(Swatch::color("Brand", Color::cmyk(0.9, 0.0, 0.4, 0.2)));
        let st = d.styles_mut();
        st.paragraph.push(style("Lead", None, 14.0, None));
        st.paragraph.push(style("Caption", Some("Lead"), 9.0, Some("Brand")));
        st.paragraph.push(style("Heading", None, 30.0, None));
        let mut notes = d.layers[0].clone();
        (notes.id, notes.name) = (LayerId(d.alloc()), "Notes".into());
        d.layers.insert(0, notes.clone());
        let parent = d.add_parent("C", "Chapter", 1, 12.0, Margins::uniform(36.0));
        let at = d.parent_index(parent).unwrap();
        d.add_text_frame(SpreadRef::Parent(at), Rect::new(36.0, 700.0, 200.0, 740.0), notes.id, "Folio", ParaFormat::default())?;
        d.apply_parent(&[1], Some(parent))?;
        let para = |name: &str| ParaFormat { style: name.into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 72.0, 300.0, 200.0), notes.id, "Moved caption", para("Caption"))?;
        d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 300.0, 300.0, 400.0), d.default_layer(), "Moved heading", para("Heading"))?;
        // A layer only the page that stays uses.
        let mut stays = d.layers[0].clone();
        (stays.id, stays.name) = (LayerId(d.alloc()), "Stays here".into());
        d.layers.insert(0, stays.clone());
        d.add_text_frame(SpreadRef::Doc(2), Rect::new(72.0, 72.0, 300.0, 200.0), stays.id, "Left behind", ParaFormat::default())?;
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        d.styles_mut().paragraph.push(style("Heading", None, 48.0, None));
        Ok(())
    })
    .unwrap();
    s.set_active(0);
    s
}

/// Moved pages arrive where asked with their objects, and bring the styles, swatches, layers and
/// parents they use that the other document lacks; a style it has keeps its definition. Each
/// document gets an undo step of its own.
#[test]
fn moved_pages_bring_what_they_use_into_the_other_document() {
    let mut s = two_documents();
    let heading_there = s.documents()[1].doc.styles.para("Heading").cloned();
    let r = s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "before": 1})).unwrap();
    assert_eq!((r["document"].as_u64(), r["page"].as_u64(), r["pages"].as_u64()), (Some(1), Some(1), Some(1)));
    assert_eq!(s.active_index(), Some(0), "the document the pages left stays active");
    assert_eq!(s.doc().unwrap().doc.page_count(), 2, "the page left this document");
    assert!(text_on(&s.doc().unwrap().doc, 1, "Moved").is_none());

    let d = &s.documents()[1].doc;
    d.check().unwrap();
    assert_eq!(d.page_count(), 3);
    let caption = text_on(d, 1, "Moved caption").expect("the caption is on the page the move made");
    assert!(text_on(d, 1, "Moved heading").is_some());
    assert!(d.styles.para("Caption").is_some() && d.styles.para("Lead").is_some(), "the style and the one it is based on came along");
    assert!(d.swatch("Brand").is_some(), "with the swatch the style uses");
    assert_eq!(d.styles.para("Heading").cloned(), heading_there, "a style of the same name there keeps its definition");
    let layer = d.item(caption).unwrap().layer;
    assert_eq!(d.layer(layer).map(|l| l.name.as_str()), Some("Notes"), "the caption stays on its layer");
    assert!(d.layers.iter().all(|l| l.name != "Stays here"), "a layer no moved object uses stays behind");
    let parent = d.page(1).and_then(|pg| pg.parent).and_then(|id| d.parent_index(id)).map(|i| &d.parents[i]).expect("the page keeps a parent");
    assert_eq!(parent.parent.as_ref().map(|i| i.label()).as_deref(), Some("C-Chapter"));
    assert!(!parent.items.is_empty(), "the parent came with its objects");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_count(), 3, "undo here brings the page back");
    assert_eq!(s.documents()[1].doc.page_count(), 3, "and leaves the other document alone");
    s.set_active(1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_count(), 2, "undo there takes the copy away");
}

/// Moving every page would leave the document without one, and a delete flag that is not true or
/// false is no answer: both are refused, with neither document changed; copying every page is allowed.
#[test]
fn moving_every_page_is_refused_but_copying_them_is_not() {
    let mut s = two_documents();
    let before: Vec<_> = s.documents().iter().map(|st| st.doc.clone()).collect();
    assert!(s.execute("layout.pages.moveToDocument", &json!({"pages": "all", "document": 1})).is_err());
    assert!(s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "deleteAfterMoving": "false"})).is_err());
    assert!(s.documents().iter().zip(&before).all(|(st, d)| std::sync::Arc::ptr_eq(&st.doc, d)));
    s.execute("layout.pages.moveToDocument", &json!({"pages": "all", "document": 1, "deleteAfterMoving": false})).unwrap();
    assert_eq!((s.documents()[0].doc.page_count(), s.documents()[1].doc.page_count()), (3, 5));
}

/// A moved page keeps its guides on the layer of the same name there, its parent overlay setting, and
/// the character styles its paragraphs' own settings name.
#[test]
fn a_moved_page_keeps_its_guide_layers_overlay_and_drop_cap_style() {
    let mut s = two_documents();
    s.edit(|d, _| {
        let notes = d.layers.iter().find(|l| l.name == "Notes").map(|l| l.id);
        let chars = CharAttrs { size: Some(40.0), ..Default::default() };
        d.styles_mut().character.push(CharacterStyle { name: "Initial".into(), based_on: None, chars, shortcut: String::new() });
        let (si, pi) = d.page_loc(1).unwrap();
        let pg = &mut Arc::make_mut(&mut d.spreads[si]).pages[pi];
        pg.guides.push(Guide { orientation: Orientation::Horizontal, position: 100.0, spread: false, locked: false, layer: notes, liquid: false });
        pg.show_parent_overlay = true;
        let para = ParaFormat { para: ParaAttrs { drop_cap_style: Some("Initial".into()), ..Default::default() }, ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(si), Rect::new(72.0, 420.0, 300.0, 500.0), d.default_layer(), "Dropped", para)?;
        Ok(())
    })
    .unwrap();
    s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "before": 1})).unwrap();
    let d = &s.documents()[1].doc;
    let page = d.page(1).unwrap();
    assert!(page.show_parent_overlay);
    let layer = page.guides.first().and_then(|g| g.layer).and_then(|l| d.layer(l));
    assert_eq!(layer.map(|l| l.name.as_str()), Some("Notes"), "the guide is on a layer of this document");
    assert!(d.styles.char_style("Initial").is_some(), "the drop cap style came along");
}

/// A move is one entry in the journal, not three, and a list of no pages is refused as such.
#[test]
fn a_move_is_one_journal_entry_and_no_pages_is_refused() {
    let mut s = two_documents();
    let start = s.journal.len();
    let e = s.execute("layout.pages.moveToDocument", &json!({"pages": [], "document": 1})).unwrap_err();
    assert!(e.to_string().contains("no page"), "{e}");
    assert!(s.execute("layout.pages.copyFromDocument", &json!({"pages": [], "document": 1})).is_err());
    assert_eq!(s.journal.len(), start);
    s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1})).unwrap();
    let ids: Vec<&str> = s.journal[start..].iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["layout.pages.moveToDocument"]);
}

/// A page wider than the other document's moves in beside one of its pages: that page's objects
/// stay on it.
#[test]
fn a_wider_page_keeps_its_neighbours_objects_on_their_page() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        crate::cmd::layout::resize_pages(d, &[2], Some(792.0), None);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    s.edit(|d, _| {
        let (si, pi) = d.page_loc(1).unwrap();
        let b = d.spreads[si].pages[pi].bounds();
        d.add_text_frame(SpreadRef::Doc(si), Rect::new(b.x0 + 72.0, 72.0, b.x0 + 200.0, 200.0), d.default_layer(), "Stays", ParaFormat::default())?;
        Ok(())
    })
    .unwrap();
    s.set_active(0);
    s.execute("layout.pages.moveToDocument", &json!({"pages": [1], "document": 1, "before": 1})).unwrap();
    let d = &s.documents()[1].doc;
    let moved = d.page(1).unwrap();
    assert!(moved.width > d.page(2).unwrap().width, "the page kept its width");
    let stays = text_on(d, 2, "Stays").expect("the neighbour's object is still on the neighbour");
    let (page, frame) = (d.page(2).unwrap().bounds(), d.item(stays).unwrap().bounds());
    assert!(frame.x0 >= page.x0 && frame.x1 <= page.x1, "inside its page: {frame:?} in {page:?}");
}

/// The text of the objects of the parent of page `page`.
fn parent_texts(d: &Document, page: usize) -> Vec<String> {
    let parent = d.page(page).and_then(|pg| pg.parent).and_then(|id| d.parent_index(id)).map(|i| &d.parents[i]).expect("the page has a parent");
    parent.items.iter().filter_map(|it| it.text_frame()).filter_map(|tf| d.story(tf.story)).map(|st| st.text.clone()).collect()
}

/// A parent copied under a new prefix is not taken for a parent of the other document that is
/// still to come: each page ends up under a parent with its own objects.
#[test]
fn a_parent_copied_under_a_new_prefix_is_not_mistaken_for_another_one() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        let layer = d.default_layer();
        for (k, (prefix, text)) in [("B", "Bee"), ("C", "See")].into_iter().enumerate() {
            let parent = d.add_parent(prefix, "Parent", 1, 12.0, Margins::uniform(36.0));
            let at = d.parent_index(parent).unwrap();
            d.add_text_frame(SpreadRef::Parent(at), Rect::new(36.0, 700.0, 200.0, 740.0), layer, text, ParaFormat::default())?;
            d.apply_parent(&[k], Some(parent))?;
        }
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        d.add_parent("B", "Cover", 1, 12.0, Margins::uniform(36.0));
        Ok(())
    })
    .unwrap();
    s.set_active(0);
    s.execute("layout.pages.moveToDocument", &json!({"pages": "all", "document": 1, "deleteAfterMoving": false})).unwrap();
    let d = &s.documents()[1].doc;
    d.check().unwrap();
    assert_eq!(parent_texts(d, 1), ["Bee"]);
    assert_eq!(parent_texts(d, 2), ["See"]);
    let labels: Vec<String> = d.parents.iter().filter_map(|p| p.parent.as_ref().map(|i| i.label())).collect();
    let unique: std::collections::HashSet<_> = labels.iter().collect();
    assert_eq!(unique.len(), labels.len(), "no two parents share a label: {labels:?}");
}

/// A parent both documents have, based on a parent both have: a page's override of the base's
/// object keeps hiding it after the move.
#[test]
fn an_override_of_a_base_parents_object_keeps_hiding_it_when_the_parent_is_reused() {
    let template = |d: &mut Document| {
        let layer = d.default_layer();
        let a = d.parents[0].id;
        d.add_text_frame(SpreadRef::Parent(0), Rect::new(36.0, 20.0, 200.0, 40.0), layer, "Header", ParaFormat::default()).unwrap();
        let b = d.add_parent("B", "Parent", 1, 12.0, Margins::uniform(36.0));
        let at = d.parent_index(b).unwrap();
        Arc::make_mut(&mut d.parents[at]).parent.as_mut().unwrap().based_on = Some(a);
        b
    };
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        let b = template(d);
        d.apply_parent(&[0], Some(b))?;
        let header = d.parents[0].items[0].id;
        let (local, _) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 20.0, 200.0, 40.0), d.default_layer(), "Local", ParaFormat::default())?;
        d.item_mut(local).unwrap().overrides = Some(header);
        let (si, pi) = d.page_loc(0).unwrap();
        Arc::make_mut(&mut d.spreads[si]).pages[pi].overridden.push(header);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        template(d);
        Ok(())
    })
    .unwrap();
    s.set_active(0);
    s.execute("layout.pages.moveToDocument", &json!({"pages": "1", "document": 1})).unwrap();
    let d = &s.documents()[1].doc;
    d.check().unwrap();
    let (si, pi) = d.page_loc(1).unwrap();
    let hidden = &d.spreads[si].pages[pi].overridden;
    assert_eq!(hidden.as_slice(), [d.parents[0].items[0].id], "the base's header stays hidden on the moved page");
    let local = text_on(d, 1, "Local").and_then(|id| d.item(id)).unwrap();
    assert_eq!(local.overrides, hidden.first().copied());
}

/// Text under a hidden condition stays hidden in the other document.
#[test]
fn text_under_a_hidden_condition_stays_hidden_after_the_move() {
    let mut s = two_documents();
    s.edit(|d, _| {
        d.conditions.push(designcraft_doc::Condition { name: "Answers".into(), color: [200, 0, 0], visible: false });
        let id = text_on(d, 1, "Moved caption").unwrap();
        let sid = d.item(id).and_then(|it| it.text_frame()).unwrap().story;
        d.story_mut(sid).unwrap().format_chars(0..5, |f| f.over.conditions = Some(vec!["Answers".into()]));
        Ok(())
    })
    .unwrap();
    assert!(s.documents()[1].doc.conditions.is_empty());
    s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "before": 1})).unwrap();
    let d = &s.documents()[1].doc;
    assert!(d.conditions_hide(&["Answers".to_string()]), "the condition came along, hidden");
}

/// A table style that comes with the pages keeps its shortcut only where no style there holds the
/// chord, and the result says which shortcut was not kept.
#[test]
fn a_shortcut_an_incoming_table_style_loses_is_reported() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let (_, story) = s
        .edit(|d, _| {
            let layer = d.default_layer();
            Ok(d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 72.0, 400.0, 300.0), layer, "", ParaFormat::default())?)
        })
        .unwrap();
    s.execute("text.select", &json!({"story": story.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "shortcut": "Ctrl+Alt+1"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid"})).unwrap();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Holder", "shortcut": "Ctrl+Alt+1"})).unwrap();
    s.set_active(0);

    let r = s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "deleteAfterMoving": false})).unwrap();
    let warnings = r["warnings"].as_array().map(|w| w.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>()).unwrap_or_default();
    assert!(warnings.iter().any(|w| w.contains("Grid")), "the lost shortcut is reported: {r}");
    let styles = &s.documents()[1].doc.styles;
    assert!(styles.table.iter().any(|t| t.name == "Grid" && t.shortcut.is_empty()), "the table style came without its shortcut");
    assert!(styles.cell.iter().any(|c| c.name == "Holder" && !c.shortcut.is_empty()), "the style there keeps it");
}

/// A live caption that goes to another document with its picture follows the copy there. One whose picture stays behind
/// keeps its text and follows nothing: its picture's id is another object's there.
#[test]
fn live_captions_follow_the_copies_of_their_pictures() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let picture = |s: &mut Session, spread: serde_json::Value, alt: &str| {
        let id = s.execute("frame.create", &json!({"spread": spread, "rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": alt, "ids": [id]})).unwrap();
        id
    };
    let stays = picture(&mut s, json!(0), "Stays");
    let goes = picture(&mut s, json!(1), "Harbour");
    // On the parent of the pages, which the other document doesn't have.
    s.execute("layout.parents.options", &json!({"parent": "A", "prefix": "S", "name": "Sheets"})).unwrap();
    let shown = picture(&mut s, json!({"kind": "parent", "index": 0}), "Logo");
    let caption = |s: &mut Session, of: u64| {
        let r = s.execute("object.caption", &json!({"ids": [of], "text": "Photo: {altText}", "live": true})).unwrap();
        designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap())
    };
    caption(&mut s, goes);
    // The captions of the picture on page 1 and of the parent's, moved to page 2.
    for of in [stays, shown] {
        let away = caption(&mut s, of);
        s.edit(|d, _| {
            let it = d.take_item(away)?;
            d.insert_item(SpreadRef::Doc(1), Arc::unwrap_or_clone(it), None)?;
            Ok(())
        })
        .unwrap();
    }
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    for k in 0..6 {
        s.execute("frame.create", &json!({"rect": [72 + 10 * k, 72, 172 + 10 * k, 172]})).unwrap();
    }
    s.set_active(0);
    s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "deleteAfterMoving": false})).unwrap();
    s.set_active(1);
    let d = &s.doc().unwrap().doc;
    let there = |text: &str| text_on(d, 1, text).and_then(|id| d.item(id)).expect("the caption came along");
    let source = there("Photo: Harbour").live_caption.as_ref().expect("still a live caption").source;
    let logo = there("Photo: Logo").live_caption.as_ref().expect("still a live caption").source;
    assert!(d.parents.iter().any(|sp| sp.items.iter().any(|it| it.id == logo && it.alt_text == "Logo")), "the copy on the copied parent");
    assert_eq!(d.item(source).map(|it| it.alt_text.as_str()), Some("Harbour"), "the copy of its picture");
    assert!(there("Photo: Stays").live_caption.is_none());
}

/// So does a live caption anchored in a table cell or in a footnote.
#[test]
fn live_captions_in_cells_and_notes_follow_the_copies_of_their_pictures() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let picture = s.execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.altText", &json!({"text": "Harbour", "ids": [picture]})).unwrap();
    let text = json!({"spread": 1, "rect": [72, 300, 500, 600], "content": "text", "text": "Plate"});
    let frame = designcraft_doc::ItemId(s.execute("frame.create", &text).unwrap()["id"].as_u64().unwrap());
    let story = s.doc().unwrap().doc.item(frame).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": story.0, "anchor": 5, "focus": 5})).unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    let captions: Vec<_> = (0..2)
        .map(|_| {
            let r = s.execute("object.caption", &json!({"ids": [picture], "text": "Photo: {altText}", "live": true})).unwrap();
            designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap())
        })
        .collect();
    s.edit(|d, _| {
        let mut anchored = Vec::new();
        for id in &captions {
            anchored.push(designcraft_doc::AnchoredObject::new(Arc::unwrap_or_clone(d.take_item(*id)?), Default::default()));
        }
        let st = d.story_mut(story).unwrap();
        st.insert_note(0, "Note", ParaFormat::default()).unwrap();
        Arc::make_mut(&mut st.notes[0]).text.insert_object(0, anchored.remove(0));
        Arc::make_mut(st.tables.values_mut().next().unwrap()).cells[0].text.insert_object(0, anchored.remove(0));
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.set_active(0);
    s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1, "deleteAfterMoving": false})).unwrap();
    let d = &s.documents()[1].doc;
    let copy = d.stories.values().find(|st| !st.tables.is_empty()).expect("the text came along");
    let in_note = &copy.notes[0].text.objects[0].item;
    let in_cell = &copy.tables.values().next().unwrap().cells[0].text.objects[0].item;
    for (place, caption) in [("note", in_note), ("cell", in_cell)] {
        let source = caption.live_caption.as_ref().unwrap_or_else(|| panic!("in the {place}: still a live caption")).source;
        assert_eq!(d.item(source).map(|it| it.alt_text.as_str()), Some("Harbour"), "in the {place}");
    }
}
