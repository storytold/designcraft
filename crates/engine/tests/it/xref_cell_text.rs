//! Cross-references in table cells: they show their destination's page, follow it, and link to it in PDF.
use designcraft_compose::find_cell_placed;
use designcraft_doc::{CellAddr, ItemId, Selection, StoryId, TextSel, XREF_MARK};
use designcraft_engine::Session;
use designcraft_engine::cmd::base64_decode;
use serde_json::{Value, json};

fn run(s: &mut Session, cmd: &str, p: &Value) -> Value {
    s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn caret(s: &mut Session, sid: StoryId, cell: Option<CellAddr>, at: usize) {
    s.doc_mut().unwrap().selection = Selection::text(TextSel { cell, ..TextSel::caret(sid, at) });
}

fn cell_text(s: &Session, sid: StoryId, cell: CellAddr) -> String {
    s.doc().unwrap().doc.text_story(sid, Some(cell)).unwrap().text.clone()
}

/// A frame on page 1 whose table has "See ." in its last cell, and the paragraph "Results" on page 3.
struct Fixture {
    frame: ItemId,
    sid: StoryId,
    cell: CellAddr,
}

/// `nested`: the table with the text is inside a cell of the frame's table.
fn fixture(nested: bool) -> (Session, Fixture) {
    let mut s = Session::new();
    run(&mut s, "file.new", &json!({"pages": 3, "facingPages": false}));
    let spread = s.doc().unwrap().doc.page_loc(2).unwrap().0;
    run(&mut s, "frame.create", &json!({"spread": spread, "rect": [72, 72, 400, 200], "content": "text", "text": "Results"}));
    let r = run(&mut s, "frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Prices"}));
    let (frame, sid) = (ItemId(r["id"].as_u64().unwrap()), StoryId(r["story"].as_u64().unwrap()));
    caret(&mut s, sid, None, "Prices".len());
    let insert = |s: &mut Session| {
        let table = run(s, "table.insert", &json!({"rows": 2, "cols": 2}))["table"].as_u64().unwrap();
        CellAddr { table, row: 1, col: 1 }
    };
    let mut cell = insert(&mut s);
    if nested {
        caret(&mut s, sid, Some(cell), 0);
        cell = insert(&mut s);
    }
    caret(&mut s, sid, Some(cell), 0);
    run(&mut s, "text.insert", &json!({"text": "See ."}));
    caret(&mut s, sid, Some(cell), "See ".len());
    (s, Fixture { frame, sid, cell })
}

/// The one reference `xref.list` gives, which must be the one in `cell`.
fn listed(s: &mut Session, f: &Fixture) -> Value {
    let rows = run(s, "xref.list", &json!({}));
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!((&rows[0]["story"], &rows[0]["cell"]), (&json!(f.sid.0), &json!(f.cell)), "{rows}");
    rows[0].clone()
}

/// The page `anchor.list` gives for the reference's destination.
fn destination_page(s: &mut Session, target: &Value) -> String {
    let anchors = run(s, "anchor.list", &json!({}));
    let hit = anchors.as_array().unwrap().iter().find(|a| a["id"] == *target).unwrap_or_else(|| panic!("no {target} in {anchors}"));
    hit["page"].as_str().unwrap().to_owned()
}

/// The glyphs the cell shows on its page.
fn shown_glyphs(s: &Session, f: &Fixture) -> Vec<u32> {
    let d = s.doc().unwrap().doc.clone();
    let cs = s.cache.get(&d, f.sid, None);
    let placed = find_cell_placed(&cs, f.cell.table, f.cell.row, f.cell.col).expect("the cell is composed");
    let lines = placed.cell.text.frames.iter().flat_map(|ft| &ft.lines);
    lines.flat_map(|l| &l.glyphs).filter(|g| g.visible && g.adv > 0.0).map(|g| g.gid).collect()
}

/// The glyphs the cell shows when `text` is typed in it, leaving the document as it was.
fn typed_glyphs(s: &mut Session, f: &Fixture, text: &str) -> Vec<u32> {
    let len = cell_text(s, f.sid, f.cell).len();
    s.doc_mut().unwrap().selection = Selection::text(TextSel { anchor: 0, cell: Some(f.cell), ..TextSel::caret(f.sid, len) });
    run(s, "text.insert", &json!({"text": text}));
    let glyphs = shown_glyphs(s, f);
    run(s, "edit.undo", &json!({}));
    glyphs
}

/// The reference in the cell shows its destination's page, in the list and as composed.
fn assert_shows_destination_page(s: &mut Session, f: &Fixture) -> String {
    // Composed first: what the page shows must not wait for a command that looks references up.
    let glyphs = shown_glyphs(s, f);
    let row = listed(s, f);
    let page = destination_page(s, &row["target"]);
    let text = row["text"].as_str().unwrap();
    assert!(text.ends_with(&format!(" {page}")), "{text:?} gives page {page}");
    assert_eq!(glyphs, typed_glyphs(s, f, &format!("See {text}.")), "the cell shows {text:?}");
    page
}

#[test]
fn a_reference_in_a_cell_follows_its_destinations_page_and_survives_a_save() {
    for nested in [false, true] {
        let (mut s, f) = fixture(nested);
        run(&mut s, "xref.insert", &json!({"paragraph": "Results", "format": "Page Number"}));
        assert_eq!(cell_text(&s, f.sid, f.cell), format!("See {XREF_MARK}."), "the reference is at the caret");
        let before = assert_shows_destination_page(&mut s, &f);

        run(&mut s, "layout.pages.insert", &json!({"count": 9, "after": 0}));
        let after = assert_shows_destination_page(&mut s, &f);
        assert_ne!(before, after, "the destination moved (nested: {nested})");

        let row = listed(&mut s, &f);
        let saved = run(&mut s, "file.serialize", &json!({}));
        let mut s = Session::new();
        run(&mut s, "file.openBytes", &json!({"name": "a.designcraft", "base64": saved["base64"]}));
        assert_eq!(listed(&mut s, &f), row, "nested: {nested}");
        assert_eq!(assert_shows_destination_page(&mut s, &f), after, "nested: {nested}");
    }
}

/// The destination's new anchor mark goes into the host story before the table: offsets in the cell
/// do not move with it.
#[test]
fn a_destination_in_the_tables_own_story_leaves_the_caret_in_the_cell() {
    let (mut s, f) = fixture(false);
    let before = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
    run(&mut s, "xref.insert", &json!({"story": f.sid.0, "para": 0, "format": "Page Number"}));
    assert_eq!(cell_text(&s, f.sid, f.cell), format!("See {XREF_MARK}."));
    let sel = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((sel.cell, sel.focus), (Some(f.cell), format!("See {XREF_MARK}").len()), "the caret is after the reference");
    assert_shows_destination_page(&mut s, &f);

    run(&mut s, "edit.undo", &json!({}));
    assert_eq!(serde_json::to_value(&s.doc().unwrap().doc).unwrap(), before, "undo takes back the reference and its anchor");
    assert_eq!(run(&mut s, "xref.list", &json!({})), json!([]));
}

#[test]
fn a_format_change_names_the_reference_by_its_cell() {
    let (mut s, f) = fixture(false);
    run(&mut s, "xref.insert", &json!({"paragraph": "Results", "format": "Page Number"}));
    caret(&mut s, f.sid, None, 0);
    run(&mut s, "xref.insert", &json!({"paragraph": "Results", "format": "Page Number"}));
    let texts = |s: &mut Session| {
        let rows = run(s, "xref.list", &json!({}));
        let text = |in_cell: bool| rows.as_array().unwrap().iter().find(|r| r.get("cell").is_some() == in_cell).unwrap()["text"].clone();
        (text(false), text(true))
    };
    let (story, cell) = texts(&mut s);
    run(&mut s, "xref.setFormat", &json!({"story": f.sid.0, "cell": f.cell, "index": 0, "format": "Full Paragraph"}));
    let (story_after, cell_after) = texts(&mut s);
    assert_eq!(story_after, story, "the story's own reference keeps its format");
    assert_ne!(cell_after, cell);
    let outside = CellAddr { row: 9, ..f.cell };
    assert!(s.execute("xref.setFormat", &json!({"story": f.sid.0, "cell": outside, "index": 0, "format": "Full Paragraph"})).is_err());
}

#[test]
fn footnotes_refuse_references_and_cells_refuse_anchors_truthfully() {
    let (mut s, _) = fixture(false);
    let e = s.execute("anchor.create", &json!({"name": "Here"})).unwrap_err().to_string();
    assert!(e.contains("text anchors") && e.contains("table cells"), "{e}");

    let r = run(&mut s, "frame.create", &json!({"rect": [72, 420, 400, 600], "content": "text", "text": "Body"}));
    caret(&mut s, StoryId(r["story"].as_u64().unwrap()), None, "Body".len());
    run(&mut s, "footnote.insert", &json!({"text": "Note"}));
    assert!(s.doc().unwrap().selection.text.unwrap().cell.is_some_and(|c| c.footnote_id().is_some()), "the caret is in the footnote");
    let before = s.doc().unwrap().doc.clone();
    let e = s.execute("xref.insert", &json!({"paragraph": "Results"})).unwrap_err().to_string();
    assert!(e.contains("not footnotes") && !e.contains("not table cells"), "{e}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
}

/// Each link annotation of the PDF: the page it is on, its rectangle from the page's top left, and
/// the page it goes to.
fn links(bytes: Vec<u8>) -> Vec<(usize, [f64; 4], usize)> {
    use craft_pdf::cos::{Dict, Document, ObjRef, Object};
    fn leaves(file: &Document, node: ObjRef, out: &mut Vec<ObjRef>) {
        match file.dict(&Object::Ref(node)).and_then(|d| d.get(b"Kids").map(|kids| file.resolve(kids))) {
            Some(kids) => kids.as_array().unwrap().iter().for_each(|k| leaves(file, k.as_ref().unwrap(), out)),
            None => out.push(node),
        }
    }
    let file = Document::open(std::sync::Arc::new(bytes)).unwrap();
    let catalog = file.dict(&Object::Ref(file.root().unwrap())).unwrap();
    let mut pages = Vec::new();
    leaves(&file, catalog.reference(b"Pages").unwrap(), &mut pages);
    let numbers = |d: &Dict, key: &[u8]| -> [f64; 4] {
        let v: Vec<f64> = file.resolve(d.get(key).unwrap()).as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
        v.try_into().unwrap()
    };
    let mut out = Vec::new();
    for (on, page) in pages.iter().enumerate() {
        let page = file.dict(&Object::Ref(*page)).unwrap();
        let top = numbers(&page, b"MediaBox")[3];
        for a in page.get(b"Annots").and_then(|a| file.resolve(a).as_array().cloned()).unwrap_or_default() {
            let a = file.dict(&a).unwrap();
            let action = a.get(b"A").and_then(|a| file.dict(a));
            let dest = a.get(b"Dest").or_else(|| action.as_ref()?.get(b"D")).unwrap();
            let target = file.resolve(dest).as_array().unwrap()[0].as_ref().unwrap();
            let [x0, y0, x1, y1] = numbers(&a, b"Rect");
            out.push((on, [x0, top - y1, x1, top - y0], pages.iter().position(|p| *p == target).unwrap()));
        }
    }
    out
}

#[test]
fn the_pdf_links_a_reference_in_a_cell_to_its_destinations_page() {
    for nested in [false, true] {
        let (mut s, f) = fixture(nested);
        run(&mut s, "xref.insert", &json!({"paragraph": "Results", "format": "Page Number"}));
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, f.sid, None);
        let placed = find_cell_placed(&cs, f.cell.table, f.cell.row, f.cell.col).unwrap();
        let it = d.item(f.frame).unwrap();
        let cell = d.text_xf(it).transform_rect_bbox(placed.rect());
        for tagged in [false, true] {
            let r = run(&mut s, "file.exportPdf", &json!({"tagged": tagged}));
            let pdf = base64_decode(r["base64"].as_str().unwrap());
            let found = links(pdf);
            let [(on, [x0, y0, x1, y1], to)] = found[..] else { panic!("one link (nested: {nested}, tagged: {tagged}): {found:?}") };
            assert_eq!(d.page_of_item(f.frame), Some(on));
            let row = listed(&mut s, &f);
            assert_eq!(d.page_name(to), destination_page(&mut s, &row["target"]));
            assert!(x1 > x0 && y1 > y0, "the link covers something: {found:?}");
            assert!(x0 > cell.x0 && x1 < cell.x1 && y0 > cell.y0 - 1.0 && y1 < cell.y1 + 1.0, "{found:?} is in the cell {cell:?}");
        }
    }
}

/// The caret after an inserted reference is a caret in the cell's text: the cell selected before is
/// not, or the next character typed would replace the whole cell, reference and all.
#[test]
fn typing_after_a_reference_put_in_a_selected_cell_keeps_it() {
    let (mut s, f) = fixture(false);
    run(&mut s, "table.toggleSelection", &json!({}));
    assert!(s.doc().unwrap().selection.cells.is_some(), "the cell is selected");
    run(&mut s, "xref.insert", &json!({"paragraph": "Results", "format": "Page Number"}));
    let with_reference = cell_text(&s, f.sid, f.cell);
    assert!(with_reference.contains(XREF_MARK) && with_reference.contains("See ."), "{with_reference:?}");

    run(&mut s, "text.insert", &json!({"text": "x"}));
    let typed = cell_text(&s, f.sid, f.cell);
    assert_eq!(typed.replacen('x', "", 1), with_reference, "typing only adds to the text");
    assert!(typed.contains(&format!("{XREF_MARK}x")), "typed after the reference: {typed:?}");
    listed(&mut s, &f);
}

/// Cut and pasted text keeps its reference in story text and in a cell; a footnote, which takes no
/// reference, still gets the text without it.
#[test]
fn a_pasted_reference_stays_where_references_go() {
    let (mut s, f) = fixture(false);
    run(&mut s, "xref.insert", &json!({"paragraph": "Results", "format": "Page Number"}));
    let before = listed(&mut s, &f);
    let whole = cell_text(&s, f.sid, f.cell);
    let all = TextSel { anchor: 0, cell: Some(f.cell), ..TextSel::caret(f.sid, whole.len()) };
    s.doc_mut().unwrap().selection = Selection::text(all);
    let cut = run(&mut s, "edit.cut", &json!({}));
    assert_eq!(run(&mut s, "xref.list", &json!({})), json!([]), "the cut took the reference");

    let body = run(&mut s, "frame.create", &json!({"rect": [72, 420, 400, 600], "content": "text", "text": "Body"}));
    let body = StoryId(body["story"].as_u64().unwrap());
    caret(&mut s, body, None, 0);
    run(&mut s, "edit.paste", &json!({"text": cut["text"]}));
    let rows = run(&mut s, "xref.list", &json!({}));
    assert_eq!((rows.as_array().unwrap().len(), &rows[0]["target"]), (1, &before["target"]), "in story text: {rows}");
    run(&mut s, "edit.undo", &json!({}));

    caret(&mut s, f.sid, Some(f.cell), 0);
    run(&mut s, "edit.paste", &json!({"text": cut["text"]}));
    assert_eq!(cell_text(&s, f.sid, f.cell), whole);
    assert_eq!(listed(&mut s, &f), before, "in a cell");
    assert_shows_destination_page(&mut s, &f);
    run(&mut s, "edit.undo", &json!({}));

    caret(&mut s, body, None, "Body".len());
    run(&mut s, "footnote.insert", &json!({"text": "Note"}));
    let note = s.doc().unwrap().selection.text.unwrap().cell.unwrap();
    assert!(note.footnote_id().is_some(), "the caret is in the footnote");
    run(&mut s, "edit.paste", &json!({"text": cut["text"]}));
    let note = cell_text(&s, body, note);
    assert!(note.contains("See .") && !note.contains(XREF_MARK), "in a footnote: {note:?}");
}

/// A reference too long for its line links on every line it shows on, and on no other.
#[test]
fn the_pdf_links_every_line_of_a_wrapped_reference() {
    const LONG: &str = "Quarterly results for the northern and southern regions, with a comparison to the year before and the outlook for the next";
    // The line before the reference ends where the reference starts.
    let lead = "Compare\u{2028}";
    for in_cell in [false, true] {
        let (mut s, f) = fixture(false);
        let spread = s.doc().unwrap().doc.page_loc(2).unwrap().0;
        run(&mut s, "frame.create", &json!({"spread": spread, "rect": [72, 220, 540, 400], "content": "text", "text": LONG}));
        let (sid, cell) = if in_cell {
            (f.sid, Some(f.cell))
        } else {
            let r = run(&mut s, "frame.create", &json!({"rect": [72, 420, 200, 700], "content": "text", "text": "."}));
            (StoryId(r["story"].as_u64().unwrap()), None)
        };
        caret(&mut s, sid, cell, 0);
        run(&mut s, "text.insert", &json!({"text": lead, "raw": true}));
        run(&mut s, "xref.insert", &json!({"paragraph": LONG, "format": "Full Paragraph"}));

        let d = s.doc().unwrap().doc.clone();
        let at = d.text_story(sid, cell).unwrap().text.find(XREF_MARK).unwrap();
        let cs = s.cache.get(&d, sid, None);
        let frames = match cell {
            Some(c) => find_cell_placed(&cs, c.table, c.row, c.col).unwrap().cell.text.frames.clone(),
            None => cs.frames.clone(),
        };
        let lines: Vec<_> = frames.iter().flat_map(|ft| &ft.lines).collect();
        let shows = |l: &&&designcraft_compose::Line| l.glyphs.iter().any(|g| g.byte == at && g.visible && g.adv > 0.0);
        let on = lines.iter().filter(shows).count();
        assert!(on > 2 && on < lines.len(), "the reference wraps, after a line without it: {on} of {}", lines.len());

        let r = run(&mut s, "file.exportPdf", &json!({}));
        let mut found = links(base64_decode(r["base64"].as_str().unwrap()));
        assert_eq!(found.len(), on, "one link for each line (in a cell: {in_cell}): {found:?}");
        found.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
        assert!(found.iter().all(|l| l.2 == found[0].2), "all go to the destination's page: {found:?}");
        assert!(found.windows(2).all(|w| w[0].1[1] < w[1].1[1]), "each on its own line: {found:?}");
    }
}
