use designcraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, data: Value) -> Value {
    s.execute(id, &data).unwrap_or_else(|error| panic!("{id} {data}: {error}"))
}

#[test]
fn fully_overset_frames_warn_in_pdf_and_print() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages":2,"facingPages":false,"width":300,"height":240}));
    let text = "This story cannot fit its first line.";
    let frame = run(&mut s, "frame.create", json!({"spread":0,"rect":[40,40,240,44],"content":"text","text":text}))["id"].clone();
    let expect = format!("{} character(s) of the story in frame {frame} do not fit", text.chars().count());
    let export = run(&mut s, "file.exportPdf", json!({}));
    let print = run(&mut s, "file.print", json!({"dryRun":true}));
    let batch = run(&mut s, "file.exportBatch", json!({"job":{"versions":[{"name":"PDF","format":"pdf"}]}}));
    let chapter = dir.path().join("chapter.designcraft");
    run(&mut s, "file.saveAs", json!({"path":chapter}));
    run(&mut s, "file.close", json!({}));
    run(&mut s, "book.new", json!({"path":dir.path().join("one.dcbook")}));
    run(&mut s, "book.add", json!({"path":chapter}));
    let book = run(&mut s, "book.exportPdf", json!({"path":dir.path().join("book.pdf")}));
    let counts =
        [export, print, batch, book].map(|r| r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains(&expect)).count());
    assert_eq!(counts, [1, 1, 1, 1], "Export, Print, Batch and Book must report the whole story");
}

fn two_pages() -> Session {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages":2,"facingPages":false,"width":300,"height":240,"margins":0}));
    s
}

fn assert_overset_output(s: &mut Session, text: &str, item: &Value, want: &[&str]) {
    for (export_pages, print_pages, named) in [(json!([1]), "1", want), (json!([2]), "2", &[][..])] {
        let export = run(s, "file.exportPdf", json!({"pages": export_pages}));
        let print = run(s, "file.print", json!({"dryRun":true,"pages": print_pages}));
        assert_eq!(export["warnings"], print["warnings"]);
        let warnings =
            export["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("do not fit")).collect::<Vec<_>>();
        let count = text.chars().count();
        let wanted = named
            .iter()
            .map(|page| format!("{page}: {count} character(s) of the story in frame {item} do not fit it and are not in the export"))
            .collect::<Vec<_>>();
        assert_eq!(warnings, wanted);
    }
}

#[test]
fn fully_overset_threads_use_the_frames_on_the_selected_sheet() {
    let text = "This story cannot fit its first line.";
    for (hidden, nonprinting, y, should_warn) in
        [(false, false, 40, true), (true, false, 40, false), (false, true, 40, false), (false, false, 241, false)]
    {
        let mut s = two_pages();
        let first = run(&mut s, "frame.create", json!({"spread":0,"rect":[40,y,240,y+4],"content":"text","text":text}));
        let last = run(&mut s, "frame.create", json!({"spread":1,"rect":[40,40,240,44],"content":"text"}));
        run(&mut s, "text.thread", json!({"from":first["id"],"to":last["id"]}));
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let first = d.item_mut(designcraft_doc::ItemId(first["id"].as_u64().unwrap())).unwrap();
        first.hidden = hidden;
        first.nonprinting = nonprinting;
        let last_item = d.item_mut(designcraft_doc::ItemId(last["id"].as_u64().unwrap())).unwrap();
        last_item.nonprinting = true;
        assert_overset_output(&mut s, text, &last["id"], if should_warn { &["page 1"] } else { &[] });
    }
}

#[test]
fn fully_overset_parent_frame_warns_on_the_page_that_shows_it() {
    let mut s = two_pages();
    let text = "This parent story cannot fit its first line.";
    let frame = run(&mut s, "frame.create", json!({"spread":{"kind":"parent","index":0},"rect":[40,40,240,44],"content":"text","text":text}));
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0].show_parent_items = false;
    assert_overset_output(&mut s, text, &frame["id"], &["page 1"]);
}

#[test]
fn fully_overset_anchors_in_body_notes_and_cells_warn_on_the_hosts_sheet() {
    use designcraft_doc::{OBJECT_MARK, StoryId};
    let text = "This anchored story cannot fit its first line.";
    for container in ["body", "footnote", "cell"] {
        let mut s = two_pages();
        let host = run(&mut s, "frame.create", json!({"spread":0,"rect":[20,20,280,210],"content":"text","text":"Before after."}));
        let inner = run(&mut s, "frame.create", json!({"spread":0,"rect":[0,0,50,4],"content":"text","text":text}));
        run(&mut s, "anchored.insert", json!({"ids":[inner["id"]],"story":host["story"],"pos":7,"position":"inline"}));
        let sid = StoryId(host["story"].as_u64().unwrap());
        if container != "body" {
            run(&mut s, "text.select", json!({"story":sid.0,"anchor":0,"focus":0}));
            if container == "footnote" {
                run(&mut s, "footnote.insert", json!({"text":"Source"}));
            } else {
                run(&mut s, "table.insert", json!({"rows":1,"cols":1}));
            }
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let story = d.story_mut(sid).unwrap();
            let pos = story.text.find(OBJECT_MARK).unwrap();
            let object = story.objects.remove(0);
            story.delete(pos..pos + OBJECT_MARK.len_utf8());
            let nested = if container == "footnote" {
                &mut std::sync::Arc::make_mut(&mut story.notes[0]).text
            } else {
                &mut std::sync::Arc::make_mut(story.tables.values_mut().next().unwrap()).cells[0].text
            };
            let pos = nested.text.len();
            nested.insert(pos, &OBJECT_MARK.to_string());
            nested.objects[0] = object;
        }
        assert_overset_output(&mut s, text, &host["id"], &["page 1"]);
    }
}

#[test]
fn overset_thread_must_cross_the_sheet_even_when_its_box_overlaps() {
    use designcraft_doc::{ItemId, geom::Affine};
    for (offset, warn) in [(550.0, false), (535.0, true)] {
        let mut s = two_pages();
        let text = "The first line cannot fit.";
        let first = run(&mut s, "frame.create", json!({"spread":0,"rect":[0,0,108,4],"content":"text","text":text}));
        let last = run(&mut s, "frame.create", json!({"spread":1,"rect":[40,40,240,44],"content":"text"}));
        run(&mut s, "text.thread", json!({"from":first["id"],"to":last["id"]}));
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        // The sheet ends at x + y = 540. Shear the short edge while preserving the minimum.
        d.item_mut(ItemId(first["id"].as_u64().unwrap())).unwrap().xf = Affine::new([1.0, -1.0, 0.3, 1.0, 270.0, offset - 270.0]);
        d.item_mut(ItemId(last["id"].as_u64().unwrap())).unwrap().nonprinting = true;
        assert_overset_output(&mut s, text, &last["id"], if warn { &["page 1"] } else { &[] });
    }
}

fn sheet_warnings(s: &mut Session, page: Option<u32>) -> Vec<String> {
    let (pdf, dry) = page.map_or((json!({}), json!({"dryRun":true})), |p| (json!({"pages":[p]}), json!({"dryRun":true,"pages":p.to_string()})));
    let export = run(s, "file.exportPdf", pdf);
    let print = run(s, "file.print", dry);
    assert_eq!(export["warnings"], print["warnings"]);
    export["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.contains("missing-glyph") || w.contains("do not fit"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn empty_notdef_alone_still_warns_on_its_sheet() {
    use designcraft_fonts::{FontDb, testing};
    let family = "DC Test Sheet Empty Notdef";
    let font = testing::font_with(family, &['a']).unwrap();
    FontDb::global().add_font(testing::with_empty_notdef(font).unwrap());
    let mut s = two_pages();
    let f = run(&mut s, "frame.create", json!({"rect":[20,20,260,100],"content":"text","text":"Z"}));
    run(&mut s, "text.select", json!({"story":f["story"],"anchor":0,"focus":1}));
    run(&mut s, "type.char", json!({"fontFamily":family,"fontStyle":"Regular"}));
    let warnings = sheet_warnings(&mut s, Some(1));
    assert!(warnings.iter().any(|w| w.contains(family) && w.contains("missing-glyph")), "{warnings:?}");
    assert!(sheet_warnings(&mut s, Some(2)).is_empty());
}

#[test]
fn custom_anchor_warns_on_the_facing_sheet_only() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages":3,"facingPages":true,"width":300,"height":240,"margins":0}));
    let gutter = s.doc().unwrap().doc.spreads[1].pages[1].x;
    let host = run(&mut s, "frame.create", json!({"spread":1,"rect":[gutter-250.0,40,gutter-40.0,160],"content":"text","text":"Before after."}));
    let f = run(&mut s, "frame.create", json!({"rect":[0,0,120,40],"content":"text","text":"Hi न world. ".repeat(30)}));
    run(
        &mut s,
        "anchored.insert",
        json!({"ids":[f["id"]],"story":host["story"],"pos":7,"position":"custom",
        "xRelative":"textFrame","yRelative":"anchor","xOffset":300,"keepWithinColumn":false,"spineRelative":false,"objectPoint":0,"refPoint":0}),
    );
    assert!(sheet_warnings(&mut s, Some(2)).is_empty());
    for page in [None, Some(3)] {
        let warnings = sheet_warnings(&mut s, page);
        for kind in ["missing-glyph", "do not fit"] {
            assert!(warnings.iter().any(|w| w.starts_with("page 3:") && w.contains(kind)), "{kind}: {warnings:?}");
        }
    }
}

fn mixed_thread(hidden: bool) -> Session {
    let mut s = two_pages();
    let host =
        run(&mut s, "frame.create", json!({"spread":{"kind":"parent","index":0},"rect":[20,100,280,220],"content":"text","text":"Before after."}));
    let first = run(&mut s, "frame.create", json!({"rect":[20,20,260,60],"content":"text","text":format!("Hi न. {}", "More text. ".repeat(50))}));
    let last = run(&mut s, "frame.create", json!({"rect":[0,0,120,40],"content":"text"}));
    run(&mut s, "text.thread", json!({"from":first["id"],"to":last["id"]}));
    run(&mut s, "anchored.insert", json!({"ids":[last["id"]],"story":host["story"],"pos":7,"position":"inline"}));
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.item_mut(designcraft_doc::ItemId(host["id"].as_u64().unwrap())).unwrap().hidden = hidden;
    s
}

#[test]
fn mixed_thread_keeps_document_glyphs_with_or_without_parent() {
    for hidden in [false, true] {
        let mut s = mixed_thread(hidden);
        for page in [None, Some(1), Some(2)] {
            let warnings = sheet_warnings(&mut s, page);
            let glyphs: Vec<_> = warnings.iter().filter(|w| w.contains("missing-glyph")).collect();
            assert_eq!(glyphs.len(), usize::from(page != Some(2)), "{hidden} {page:?} {warnings:?}");
            assert!(glyphs.iter().all(|w| w.starts_with("page 1:")));
        }
    }
}

#[test]
fn mixed_thread_keeps_overset_when_parent_is_hidden() {
    let mut s = mixed_thread(true);
    for page in [None, Some(1), Some(2)] {
        let warnings = sheet_warnings(&mut s, page);
        assert_eq!(warnings.iter().any(|w| w.starts_with("page 1:") && w.contains("do not fit")), page != Some(2), "{page:?} {warnings:?}");
    }
}

#[test]
fn partly_overset_thread_warns_from_the_last_composed_line() {
    for height in [4, 50] {
        let mut s = two_pages();
        let first = run(&mut s, "frame.create", json!({"rect":[20,20,260,70],"content":"text","text":"Sentence. ".repeat(100)}));
        let last = run(&mut s, "frame.create", json!({"spread":1,"rect":[20,20,260,20+height],"content":"text"}));
        run(&mut s, "text.thread", json!({"from":first["id"],"to":last["id"]}));
        for page in [2, 1] {
            let warnings = sheet_warnings(&mut s, Some(page));
            assert_eq!(warnings.iter().any(|w| w.contains("do not fit")), page == 2 || height == 4, "{page} {height} {warnings:?}");
        }
    }
}

#[test]
fn turned_cell_keeps_its_glyph_and_anchored_overset_warnings_on_the_sheet() {
    use designcraft_doc::{OBJECT_MARK, StoryId};
    use std::sync::Arc;

    let mut s = two_pages();
    // The right edge of the cell is past the trim. At 180 degrees the line and
    // its inline frame run back onto the sheet from that edge.
    let host = run(&mut s, "frame.create", json!({"rect":[20,20,325,210],"content":"text"}));
    let inner = run(&mut s, "frame.create", json!({"rect":[0,0,50,4],"content":"text","text":"Cannot fit."}));
    let sid = StoryId(host["story"].as_u64().unwrap());
    run(&mut s, "anchored.insert", json!({"ids":[inner["id"]],"story":sid.0,"pos":0,"position":"inline"}));
    run(&mut s, "text.select", json!({"story":sid.0,"anchor":0,"focus":0}));
    run(&mut s, "table.insert", json!({"rows":1,"cols":1}));
    let story = Arc::make_mut(&mut s.doc_mut().unwrap().doc).story_mut(sid).unwrap();
    let pos = story.text.find(OBJECT_MARK).unwrap();
    let object = story.objects.remove(0);
    story.delete(pos..pos + OBJECT_MARK.len_utf8());
    let table = Arc::make_mut(story.tables.values_mut().next().unwrap());
    table.columns[0].width = 300.0;
    let cell = &mut table.cells[0];
    cell.rotation = 180.0;
    cell.text.insert(0, &format!("Inside the sheet न {OBJECT_MARK}"));
    cell.text.objects[0] = object;

    let warnings = sheet_warnings(&mut s, Some(1));
    assert!(warnings.iter().any(|w| w.contains("missing-glyph")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("11 character(s)") && w.contains("do not fit")), "{warnings:?}");
    assert!(sheet_warnings(&mut s, Some(2)).is_empty());
}

#[test]
fn overset_text_on_a_hidden_spread_is_not_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = two_pages();
    run(&mut s, "frame.create", json!({"spread":1,"rect":[40,40,240,44],"content":"text","text":"This story cannot fit its first line."}));
    let chapter = dir.path().join("chapter.designcraft");
    let overset = |r: &Value| r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("do not fit")).count();
    for (hidden, want) in [(false, 1), (true, 0)] {
        run(&mut s, "layout.spreadVisibility", json!({"pages":[2],"hidden":hidden}));
        let export = run(&mut s, "file.exportPdf", json!({}));
        let print = run(&mut s, "file.print", json!({"dryRun":true}));
        run(&mut s, "file.saveAs", json!({"path":chapter}));
        let mut books = Session::new();
        run(&mut books, "book.new", json!({"path":dir.path().join(format!("{hidden}.dcbook"))}));
        run(&mut books, "book.add", json!({"path":chapter}));
        let book = run(&mut books, "book.exportPdf", json!({"path":dir.path().join(format!("{hidden}.pdf"))}));
        assert_eq!([overset(&export), overset(&print), overset(&book)], [want; 3], "hidden: {hidden}");
    }
}

/// The `warnings` of Export PDF and of a dry Print of `s`, which must agree.
fn output_warnings(s: &mut Session) -> Vec<String> {
    let export = run(s, "file.exportPdf", json!({}));
    let print = run(s, "file.print", json!({"dryRun": true}));
    assert_eq!(export["warnings"], print["warnings"]);
    export["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(str::to_owned)).collect()
}

#[test]
fn cut_table_rows_are_warned_about_in_print_and_pdf() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1}));
    let frame = run(&mut s, "frame.create", json!({"rect": [50, 50, 300, 150], "content": "text", "text": ""}));
    run(&mut s, "text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0}));
    run(&mut s, "table.insert", json!({"rows": 7, "cols": 2}));
    run(&mut s, "table.setRowHeight", json!({"rows": [0, 6], "height": 19, "mode": "atLeast"}));
    let warnings = output_warnings(&mut s);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let end = format!("of 7 do not fit (frame {}): not in the export", frame["id"]);
    assert!(warnings[0].starts_with("page 1: Overset table: rows ") && warnings[0].ends_with(&end), "{warnings:?}");
}

/// The slug prints, so overset text in a frame that only the slug area shows is missing from the file.
#[test]
fn a_frame_in_the_printed_slug_is_warned_about() {
    let mut s = two_pages();
    let text = "This story cannot fit its first line.";
    let frame = run(&mut s, "frame.create", json!({"spread": 0, "rect": [40, -30, 240, -26], "content": "text", "text": text}))["id"].clone();
    let about = |r: &Value| r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("do not fit")).count();
    for (slug, warned) in [(json!(36), 1), (json!(false), 0)] {
        let export = run(&mut s, "file.exportPdf", json!({"slug": slug}));
        let print = run(&mut s, "file.print", json!({"dryRun": true, "slug": slug}));
        assert_eq!((about(&export), about(&print)), (warned, warned), "slug {slug}, frame {frame}: {export}");
    }
}

/// A Print Parent Pages job lays the parent spread after the document's pages, and the warning names
/// the page it has there, once.
#[test]
fn print_parent_pages_warns_about_the_parents_text_on_the_laid_page() {
    let mut s = two_pages();
    let text = "This story cannot fit its first line.";
    let frame = run(
        &mut s,
        "frame.create",
        json!({"spread": {"kind": "parent", "index": 0}, "rect": [40, 40, 240, 44], "content": "text", "text": text}),
    )["id"]
        .clone();
    let print = run(&mut s, "file.print", json!({"dryRun": true, "parentPages": true}));
    let warnings: Vec<_> = print["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("do not fit")).collect();
    let n = text.chars().count();
    assert_eq!(warnings, [format!("page 3: {n} character(s) of the story in frame {frame} do not fit it and are not in the export")], "{print}");
}
