use designcraft_engine::cmd::base64_decode;
use designcraft_engine::{Session, check_params};
use serde_json::{Value, json};

/// A book of two chapters, of 3 and 2 pages.
fn book() -> (tempfile::TempDir, Session) {
    let d = tempfile::Builder::new().prefix("dc-book-export-").tempdir().unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": d.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for (name, pages) in [("a.designcraft", 3), ("b.designcraft", 2)] {
        let path = d.path().join(name).to_string_lossy().to_string();
        s.execute("file.new", &json!({"pages": pages})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Chapter"})).unwrap();
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
        s.execute("book.add", &json!({"path": path})).unwrap();
    }
    (d, s)
}

fn export(s: &mut Session, p: Value) -> (Value, Vec<u8>) {
    let r = s.execute("book.exportPdf", &p).unwrap();
    let bytes = base64_decode(r["base64"].as_str().unwrap());
    (r, bytes)
}

fn first_size(pdf: &[u8]) -> (f64, f64) {
    designcraft_render::pdf_page_sizes(pdf).unwrap()[0]
}

#[test]
fn a_page_range_counts_through_the_whole_book() {
    let (_d, mut s) = book();
    let (r, pdf) = export(&mut s, json!({"pages": "3-4"}));
    assert_eq!(r["pages"], 2);
    assert_eq!(designcraft_render::pdf_page_count(&pdf), Some(2));
    assert_eq!(export(&mut s, json!({"pages": [5]})).0["pages"], 1);
}

#[test]
fn bleed_and_marks_enlarge_pages_and_keep_their_boxes_when_merged() {
    let (_d, mut s) = book();
    let plain = first_size(&export(&mut s, json!({})).1);
    let (_, pdf) = export(&mut s, json!({"bleed": true, "marks": true}));
    let marked = first_size(&pdf);
    assert!(marked.0 > plain.0 && marked.1 > plain.1, "{marked:?} {plain:?}");
    let parsed = hayro_syntax::Pdf::new(pdf).unwrap();
    assert_eq!(parsed.pages().len(), 5);
    for page in parsed.pages().iter() {
        let rect = |key: &[u8]| page.raw().get::<hayro_syntax::object::Rect>(key).unwrap();
        let (media, bleed, trim) = (rect(b"MediaBox"), rect(b"BleedBox"), rect(b"TrimBox"));
        // The trim is the page as designed, inside its bleed, inside the sheet with the marks.
        assert!((trim.width() - plain.0).abs() < 0.1 && (trim.height() - plain.1).abs() < 0.1, "{trim:?} {plain:?}");
        assert!(bleed.x0 <= trim.x0 && bleed.y0 <= trim.y0 && bleed.x1 >= trim.x1 && bleed.y1 >= trim.y1, "{bleed:?} {trim:?}");
        assert!(media.x0 <= bleed.x0 && media.y0 <= bleed.y0 && media.x1 >= bleed.x1 && media.y1 >= bleed.y1, "{media:?} {bleed:?}");
        assert!(media.width() > trim.width() && media.height() > trim.height(), "{media:?} {trim:?}");
    }
}

#[test]
fn text_a_chapter_has_no_room_for_is_warned_about_with_its_file() {
    let (d, mut s) = book();
    let path = d.path().join("b.designcraft").to_string_lossy().to_string();
    s.execute("file.open", &json!({"path": path})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 300, 140, 320], "content": "text", "text": "far too much text ".repeat(40)})).unwrap();
    s.execute("file.save", &json!({})).unwrap();
    s.execute("file.close", &json!({})).unwrap();
    let overset = |r: &Value| -> Vec<String> {
        r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("do not fit")).map(str::to_string).collect()
    };
    let merged = overset(&export(&mut s, json!({})).0);
    assert!(merged.len() == 1 && merged[0].contains("b.designcraft"), "{merged:?}");
    // Only for pages that are exported: the frame is on the first page of the second chapter.
    assert_eq!(overset(&export(&mut s, json!({"pages": "4"})).0).len(), 1);
    assert!(overset(&export(&mut s, json!({"pages": "1-3,5"})).0).is_empty());
}

/// The widget annotations in the file itself.
fn widgets(pdf: &[u8]) -> usize {
    use hayro_syntax::object::{Array, Dict, Name};
    let parsed = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
    parsed
        .pages()
        .iter()
        .filter_map(|page| page.raw().get::<Array>(b"Annots"))
        .map(|a| a.iter::<Dict>().filter(|d| d.get::<Name>(b"Subtype").is_some_and(|n| n.as_ref() == b"Widget")).count())
        .sum()
}

/// A form field's widget stands in for its frame's text only in a file that has the widget: merging chapters drops it.
#[test]
fn overset_text_in_a_form_field_is_warned_about_when_the_merge_drops_the_widget() {
    let (d, mut s) = book();
    let path = d.path().join("b.designcraft").to_string_lossy().to_string();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [72, 300, 140, 320], "content": "text", "text": "far too much text ".repeat(40)})).unwrap();
    s.execute("form.set", &json!({"ids": [frame["id"]], "name": "Field", "kind": "textField"})).unwrap();
    s.execute("file.save", &json!({})).unwrap();
    s.execute("file.close", &json!({})).unwrap();
    let overset = |r: &Value| -> Vec<String> {
        r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("do not fit")).map(str::to_string).collect()
    };
    // Page 4 is the second chapter's first page: exported alone, the chapter's PDF keeps its widget.
    let (r, pdf) = export(&mut s, json!({"pages": "4"}));
    assert_eq!((widgets(&pdf), overset(&r)), (1, vec![]));
    let (r, pdf) = export(&mut s, json!({}));
    assert_eq!(widgets(&pdf), 0);
    let merged = overset(&r);
    assert!(merged.len() == 1 && merged[0].contains("b.designcraft"), "{merged:?}");
}

#[test]
fn a_standard_is_kept_for_one_chapter_and_refused_for_a_merge() {
    let (d, mut s) = book();
    let out = d.path().join("out.pdf");
    let e = s.execute("book.exportPdf", &json!({"standard": "x4", "path": out.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("standard"), "{e}");
    assert!(!out.exists());
    let (_, pdf) = export(&mut s, json!({"standard": "x4", "pages": "4-5"}));
    assert!(String::from_utf8_lossy(&pdf).contains("/OutputIntents"));
}

/// The dialog asks the engine's own rule, before anything is exported, so what it offers is what the export takes:
/// for every range and option set here, the answer agrees with `book.exportPdf` itself.
#[test]
fn what_the_export_dialog_is_told_is_what_the_export_does() {
    use designcraft_engine::cmd::book::{check_export_merge, export_merges};
    let (_d, mut s) = book();
    let counts = [3, 2];
    for (pages, merges) in
        [(None, true), (Some("1-3"), false), (Some("4-5"), false), (Some("3-4"), true), (Some("2,5"), true), (Some("1,2,3"), false)]
    {
        for option in [json!({}), json!({"standard": "x4"}), json!({"tagged": true})] {
            let mut p = option.clone();
            if let Some(pages) = pages {
                p["pages"] = json!(pages);
            }
            assert_eq!(export_merges(&counts, &p).unwrap(), merges, "{p}");
            let asked = check_export_merge(&counts, &p);
            let exported = s.execute("book.exportPdf", &p);
            assert_eq!(asked.is_ok(), exported.is_ok(), "{p}: {asked:?} / {exported:?}");
            if let (Err(a), Err(e)) = (asked, exported) {
                assert_eq!(a.to_string(), e.to_string(), "the dialog says what the export would");
            }
        }
    }
    // A range that does not parse is the export's to report.
    assert!(export_merges(&counts, &json!({"pages": "9"})).is_err());
    assert!(check_export_merge(&counts, &json!({"pages": "9", "standard": "x4"})).is_ok());
}

#[test]
fn options_that_cannot_be_honoured_are_errors() {
    let (_d, mut s) = book();
    for p in [
        json!({"standard": "x9"}),
        json!({"pages": "9"}),
        json!({"pages": "5,1"}),
        json!({"tagged": true}),
        json!({"view": "fitPage"}),
        json!({"author": "A. Writer"}),
    ] {
        assert!(s.execute("book.exportPdf", &p).is_err(), "{p}");
    }
}

/// A refusal of an option names the command that was called, whichever check gives it.
#[test]
fn option_errors_name_the_book_command() {
    let (_d, mut s) = book();
    for p in [
        json!({"pages": 0}),
        json!({"pages": "1-9"}),
        json!({"view": "zzz"}),
        json!({"pageLayout": "zzz"}),
        json!({"flatten": 5}),
        json!({"standard": "x9"}),
        json!({"created": "now"}),
    ] {
        let e = s.execute("book.exportPdf", &p).unwrap_err().to_string();
        assert!(e.contains("book.exportPdf") && !e.contains("file.exportPdf"), "{p}: {e}");
    }
}

#[test]
fn outside_callers_are_refused_unknown_keys() {
    for p in [json!({"standart": "x4"}), json!({"bogus": 1}), json!({"crop": true}), json!({"pageInfo": true})] {
        assert!(check_params("book.exportPdf", &p).is_err(), "{p}");
    }
    let documented = json!({"path": "a.pdf", "pages": "1", "bleed": true, "marks": {"crop": true}, "spreads": false,
        "flatten": "high", "compressImages": false, "title": "T", "standard": "x4", "tagged": true, "media": false,
        "author": "A", "created": 0, "view": "fitPage", "pageLayout": "single", "fullScreen": false,
        "bookmarksPanel": false, "advanceSeconds": 0});
    check_params("book.exportPdf", &documented).unwrap();
}

fn has(pdf: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(pdf).contains(needle)
}

/// With the default options a merge is what it was before the options came: the pages have no
/// trim or bleed box of their own to carry over (the sheet is the page), so none appears.
#[test]
fn a_merge_with_the_default_options_adds_no_page_boxes() {
    let (_d, mut s) = book();
    for p in [json!({}), json!({"compressImages": true, "flatten": "low"})] {
        let (r, pdf) = export(&mut s, p.clone());
        assert_eq!(r["pages"], 5);
        assert!(!has(&pdf, "/TrimBox") && !has(&pdf, "/BleedBox"), "{p}");
    }
    // Printer's marks give each page a trim inside its sheet, which the merge keeps.
    let (_, pdf) = export(&mut s, json!({"marks": true}));
    assert!(has(&pdf, "/TrimBox") && has(&pdf, "/BleedBox"));
}

/// A book of one chapter is that chapter as File > Export to PDF writes it (so with its title, dates
/// and viewer preferences), not a copy of its pages.
#[test]
fn a_book_of_one_chapter_is_the_chapter_exported_as_a_file() {
    let (d, mut s) = book();
    let path = d.path().join("a.designcraft").to_string_lossy().to_string();
    s.execute("book.remove", &json!({"index": 1})).unwrap();
    for p in [json!({"created": 0}), json!({"created": 0, "bleed": true, "marks": true, "spreads": true, "title": "T"})] {
        let (_, book_pdf) = export(&mut s, p.clone());
        let mut f = Session::new();
        f.execute("file.open", &json!({"path": path})).unwrap();
        let r = f.execute("file.exportPdf", &p).unwrap();
        assert_eq!(book_pdf, base64_decode(r["base64"].as_str().unwrap()), "{p}");
        assert!(has(&book_pdf, "/Title") && has(&book_pdf, "/DisplayDocTitle"), "{p}");
    }
}

/// File > Export to PDF warns about characters drawn as the font's missing-glyph box; so does the
/// book export, for each chapter, with its file.
#[test]
fn characters_a_chapter_draws_as_missing_glyph_boxes_are_warned_about_with_its_file() {
    let (d, mut s) = book();
    let path = d.path().join("b.designcraft").to_string_lossy().to_string();
    s.execute("file.open", &json!({"path": path})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "Hello 漢字 ☃ 😀 world"})).unwrap();
    let on_file = s.execute("file.exportPdf", &json!({})).unwrap()["warnings"].clone();
    assert!(on_file.as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("missing-glyph")), "{on_file}");
    s.execute("file.save", &json!({})).unwrap();
    s.execute("file.close", &json!({})).unwrap();
    let missing = |r: &Value| -> Vec<String> {
        r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("missing-glyph")).map(str::to_string).collect()
    };
    let merged = missing(&export(&mut s, json!({})).0);
    assert!(merged.len() == 1 && merged[0].starts_with(&path), "{merged:?}");
    // Only for the pages that are exported: the frame is on the first page of the second chapter.
    assert_eq!(missing(&export(&mut s, json!({"pages": "4"})).0).len(), 1);
    assert!(missing(&export(&mut s, json!({"pages": "1-3,5"})).0).is_empty());
}

/// Pages on a chapter's hidden spreads stay out of the book, and a chapter with nothing left counts as not exported:
/// what remains is a single chapter's PDF, which can keep a standard.
#[test]
fn a_book_leaves_out_the_pages_on_hidden_spreads() {
    let (d, mut s) = book();
    s.execute("file.open", &json!({"path": d.path().join("a.designcraft").to_string_lossy()})).unwrap();
    // Pages 2 and 3, which one spread holds.
    s.execute("layout.spreadVisibility", &json!({"pages": [2], "hidden": true})).unwrap();
    s.execute("file.save", &json!({})).unwrap();
    s.execute("file.close", &json!({})).unwrap();
    for (p, pages, skipped) in
        [(json!({}), 3, json!(2)), (json!({"pages": "3-4", "standard": "x4"}), 1, json!(1)), (json!({"pages": "4-5"}), 2, Value::Null)]
    {
        let (r, pdf) = export(&mut s, p.clone());
        assert_eq!((designcraft_render::pdf_page_count(&pdf), &r["skippedHidden"]), (Some(pages), &skipped), "{p}");
    }
    let e = s.execute("book.exportPdf", &json!({"pages": "2-3"})).unwrap_err().to_string();
    assert!(e.contains("hidden spread"), "{e}");
}
