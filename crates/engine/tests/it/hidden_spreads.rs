//! Pages on a hidden spread are left out of what an export writes, and the result says how many.

use std::io::Read;
use std::sync::Arc;

use designcraft_doc::{ParaFormat, SpreadRef};
use designcraft_engine::Session;
use designcraft_engine::cmd::base64_decode;
use designcraft_geom::Rect;
use serde_json::{Value, json};

/// Pages 1, 2-3 and 4-5 with a word on each spread; the middle spread is hidden.
fn middle_hidden() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 5, "facingPages": true})).unwrap();
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let layer = d.default_layer();
    for (spread, word) in ["Alder", "Birch", "Cedar"].into_iter().enumerate() {
        let left = d.spreads[spread].pages[0].bounds().x0 + 72.0;
        d.add_text_frame(SpreadRef::Doc(spread), Rect::new(left, 72.0, left + 200.0, 200.0), layer, word, ParaFormat::default()).unwrap();
    }
    assert_eq!(d.spreads.len(), 3);
    Arc::make_mut(&mut d.spreads[1]).hidden = true;
    s
}

fn bytes(r: &Value) -> Vec<u8> {
    base64_decode(r["base64"].as_str().unwrap())
}

/// Every text file of a zipped export, one after the other.
fn zip_text(r: &Value) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes(r))).unwrap();
    let mut out = String::new();
    for i in 0..z.len() {
        let mut part = Vec::new();
        z.by_index(i).unwrap().read_to_end(&mut part).unwrap();
        out.push_str(&String::from_utf8(part).unwrap_or_default());
    }
    out
}

#[test]
fn powerpoint_filters_the_pages_of_a_range() {
    let mut s = middle_hidden();
    let mut slides = |pages: Value| s.execute("file.exportPptx", &json!({"pages": pages})).map(|r| (r["slides"].clone(), r));
    for (pages, kept, left_out) in [(Value::Null, 3, 2), (json!("2-4"), 1, 2), (json!([5, 3, 1]), 2, 1)] {
        let (n, r) = slides(pages).unwrap();
        assert_eq!((n, &r["skippedHidden"]), (json!(kept), &json!(left_out)));
        assert!(!zip_text(&r).contains("Birch"));
    }
    let (_, r) = slides(json!("4-5")).unwrap();
    assert!(r.get("skippedHidden").is_none());
    let refused = slides(json!("2-3")).unwrap_err().to_string();
    assert!(refused.contains("every page of the range is on a hidden spread"), "{refused}");
}

#[test]
fn a_batch_export_leaves_out_the_images_of_a_hidden_spread() {
    let mut s = middle_hidden();
    let version = json!({"name": "PNG", "format": "png"});
    let r = s.execute("file.exportBatch", &json!({"job": {"versions": [version]}, "dryRun": true})).unwrap();
    let pages: Vec<&Value> = r["files"].as_array().unwrap().iter().map(|f| &f["pages"][0]).collect();
    assert_eq!(pages, [1, 4, 5]);
    assert_eq!(r["skippedHidden"], 2);
}

#[test]
fn epub_and_html_hold_nothing_of_a_hidden_spread() {
    let mut s = middle_hidden();
    let html = s.execute("file.exportHtml", &json!({})).unwrap();
    let epub = s.execute("file.exportEpub", &json!({})).unwrap();
    let fixed = s.execute("file.exportFixedEpub", &json!({})).unwrap();
    for (r, text) in [(&html, html["text"].as_str().unwrap().to_string()), (&epub, zip_text(&epub)), (&fixed, zip_text(&fixed))] {
        assert!(text.contains("Alder") && text.contains("Cedar"), "{text}");
        assert!(!text.contains("Birch"), "{text}");
        assert_eq!(r["skippedHidden"], 2);
    }
    assert_eq!(fixed["pages"], 3);
    assert!(zip_text(&fixed).contains("page4.xhtml"), "a page keeps its number");

    for sp in &mut Arc::make_mut(&mut s.doc_mut().unwrap().doc).spreads {
        Arc::make_mut(sp).hidden = false;
    }
    let shown = s.execute("file.exportHtml", &json!({})).unwrap();
    assert!(shown["text"].as_str().unwrap().contains("Birch"));
    assert!(shown.get("skippedHidden").is_none());
}

/// PDF, images and the booklet: the pages of a range that a hidden spread holds are left out and counted, and a
/// range of nothing else is refused before anything is written.
#[test]
fn page_exports_leave_out_the_pages_of_a_hidden_spread() {
    let mut s = middle_hidden();
    let pdf_pages = |r: &Value| designcraft_render::pdf_page_count(&bytes(r)).unwrap();
    for (p, sheets, left_out) in [
        (json!({}), 3, json!(2)),
        (json!({"pages": "2-4"}), 1, json!(2)),
        (json!({"pages": "4-5"}), 2, Value::Null),
        (json!({"spreads": true}), 2, json!(2)),
        (json!({"spreads": true, "pages": "3-4"}), 1, json!(1)),
    ] {
        let r = s.execute("file.exportPdf", &p).unwrap();
        assert_eq!((pdf_pages(&r), &r["pages"], &r["skippedHidden"]), (sheets, &json!(sheets), &left_out), "PDF {p}");
        for id in ["file.exportPng", "file.exportJpeg"] {
            let mut p = p.clone();
            p["ppi"] = json!(72);
            let r = s.execute(id, &p).unwrap();
            assert_eq!((r["images"].as_array().unwrap().len(), &r["skippedHidden"]), (sheets, &left_out), "{id} {p}");
        }
    }
    let dir = tempfile::tempdir().unwrap();
    for id in ["file.exportPdf", "file.exportPng", "file.exportJpeg"] {
        let file = dir.path().join("out");
        let refused = s.execute(id, &json!({"pages": "2-3", "path": file.to_str().unwrap()})).unwrap_err().to_string();
        assert!(refused.contains("every page of the range is on a hidden spread"), "{id}: {refused}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "{id}");
    }
    // Three pages are padded to four, on two printer spreads; all five would take four.
    let booklet = s.execute("file.printBooklet", &json!({})).unwrap();
    assert_eq!((pdf_pages(&booklet), &booklet["skippedHidden"]), (2, &json!(2)));
}
