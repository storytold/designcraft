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
