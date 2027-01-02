//! Output settings stored with the document (`document.outputSettings`) and used with
//! `useDocumentSettings`.

use designcraft_engine::Session;
use serde_json::{Value, json};

const CREATED: i64 = 1_700_000_000;

/// The PDF `file.exportPdf` writes for `params`, as base64: equal strings are equal files.
fn pdf(s: &mut Session, mut params: Value) -> String {
    params["created"] = json!(CREATED);
    s.execute("file.exportPdf", &params).unwrap()["base64"].as_str().unwrap().to_string()
}

fn stored(s: &mut Session, kind: &str) -> Value {
    s.execute("document.outputSettings", &json!({"kind": kind})).unwrap()["settings"].clone()
}

#[test]
fn stored_settings_export_as_the_same_params_given_explicitly() {
    let settings = json!({
        "marks": {"crop": true, "bleed": true, "weight": 0.5},
        "standard": "x4",
        "compression": {"color": {"downsample": "bicubic", "ppi": 150}},
    });
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Stored"})).unwrap();
    s.execute("document.outputSettings", &json!({"kind": "pdfExport", "settings": settings})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(stored(&mut s, "pdfExport").is_null(), "undo removes the stored settings");
    s.execute("edit.redo", &json!({})).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stored.designcraft");
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    assert!(!stored(&mut s, "pdfExport").is_null(), "the settings are saved with the document");

    let from_document = pdf(&mut s, json!({"useDocumentSettings": true}));
    assert_eq!(from_document, pdf(&mut s, settings.clone()), "the stored settings export as the explicit params");
    assert_ne!(from_document, pdf(&mut s, json!({})), "the stored settings change the export");

    // An explicit object merges into the stored one: only the crop marks go.
    let without_crop = pdf(&mut s, json!({"useDocumentSettings": true, "marks": {"crop": false}}));
    let mut expected = settings;
    expected["marks"]["crop"] = json!(false);
    assert_eq!(without_crop, pdf(&mut s, expected), "an explicit mark changes only that mark");
    assert_ne!(without_crop, from_document);
}

#[test]
fn settings_the_command_would_refuse_are_not_stored() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    for (kind, settings) in [
        ("pdfExport", json!({"pages": "1-2"})),
        ("pdfExport", json!({"standard": "x9"})),
        ("print", json!({"sequence": "odd", "spreads": true})),
        ("print", json!({"colorMode": "cmyk", "asBitmap": true})),
        ("print", json!({"copies": 2, "collate": true, "pagesPerJob": 1})),
    ] {
        let r = s.execute("document.outputSettings", &json!({"kind": kind, "settings": settings}));
        assert!(r.is_err(), "{kind} {settings} is refused");
    }
    assert_eq!(s.doc().unwrap().doc, before, "a refused value leaves the document unchanged");
    for settings in [
        json!({"colorMode": "rgb", "asBitmap": true}),
        json!({"asBitmap": true}),
        json!({"colorMode": "cmyk", "bitmapResolution": 300}),
        json!({"copies": 2, "collate": false, "pagesPerJob": 1}),
    ] {
        let r = s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings}));
        assert!(r.is_ok(), "{settings} prints: {r:?}");
    }
}

/// A `copies` that isn't a whole number is refused by key and value, when printing and when
/// stored, rather than printing one copy.
#[test]
fn copies_that_are_not_a_whole_number_are_refused() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let print = s.execute("file.print", &json!({"printer": "Office", "copies": "x", "dryRun": true})).unwrap_err().to_string();
    assert!(print.contains("copies") && print.contains("\"x\""), "{print}");
    let store = s.execute("document.outputSettings", &json!({"kind": "print", "settings": {"copies": "x"}})).unwrap_err().to_string();
    assert!(store.contains("copies") && store.contains("\"x\""), "{store}");
    assert!(s.execute("file.print", &json!({"printer": "Office", "copies": 2.5, "dryRun": true})).is_err());
    for whole in [json!(2), json!(2.0)] {
        assert!(s.execute("file.print", &json!({"printer": "Office", "copies": whole, "dryRun": true})).is_ok(), "{whole}");
    }
}

/// A whole-book export merges its chapters, which keeps no tags or standard: a preset exports without its tagging,
/// and a preset that sets a standard is refused by name unless the call gives the standard.
#[test]
fn a_book_of_several_chapters_exports_with_a_preset() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook")})).unwrap();
    for name in ["a.designcraft", "b.designcraft"] {
        let path = dir.path().join(name);
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
        s.execute("book.add", &json!({"path": path})).unwrap();
    }
    let r = s.execute("book.exportPdf", &json!({"preset": "Desktop Printing"})).unwrap();
    assert!(r["pages"].as_u64().unwrap() > 1, "both chapters are exported: {r}");
    let e = s.execute("book.exportPdf", &json!({"preset": "PDF/X-4"})).unwrap_err().to_string();
    assert!(e.contains("PDF/X-4"), "the refusal names the preset: {e}");
    s.execute("book.exportPdf", &json!({"preset": "PDF/X-4", "standard": "none"})).unwrap();
}

/// Print and Export PDF read `pages` as the page box names pages with `pageNumbering: "section"`,
/// and as positions without it (FND-OUT-S11): front matter i–iv, a section "SecA:" numbered 1–5,
/// then an unprefixed section numbered 1–3.
#[test]
fn section_page_numbering_reads_ranges_as_the_page_box_names_pages() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 12, "facingPages": false})).unwrap();
    s.execute("layout.section", &json!({"page": 1, "startNumber": 1, "style": "lowerRoman"})).unwrap();
    s.execute("layout.section", &json!({"page": 5, "startNumber": 1, "prefix": "SecA:"})).unwrap();
    s.execute("layout.section", &json!({"page": 10, "startNumber": 1})).unwrap();
    // Each page its own text, so exports of different pages differ.
    for spread in 0..12 {
        s.execute("frame.create", &json!({"spread": spread, "rect": [72, 72, 300, 200], "content": "text", "text": format!("Page {spread}")}))
            .unwrap();
    }

    let print = |s: &mut Session, numbering: &str| {
        s.execute("file.print", &json!({"printer": "Office", "dryRun": true, "pageNumbering": numbering, "pages": "ii-iii"}))
    };
    assert_eq!(print(&mut s, "section").unwrap()["pages"], 2);
    assert!(print(&mut s, "absolute").is_err(), "page names aren't positions");

    let by_name = pdf(&mut s, json!({"pageNumbering": "section", "pages": "SecA:2-SecA:4"}));
    assert_eq!(by_name, pdf(&mut s, json!({"pages": "6-8"})), "the section's pages, as their positions name them");
    assert_ne!(pdf(&mut s, json!({"pageNumbering": "section", "pages": "3"})), pdf(&mut s, json!({"pages": "3"})));

    let refused = s.execute("file.exportPdf", &json!({"pageNumbering": "roman"})).unwrap_err().to_string();
    assert!(refused.contains("absolute or section"), "{refused}");
}

/// A dialog that can't show a stored member stores its own settings around it: `keep` leaves the members it names as they
/// are stored, known to this build or not, or absent, and the settings are checked as a whole.
#[test]
fn kept_members_stay_as_stored() {
    use designcraft_doc::{OutputKind, OutputParams};
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let old = json!({"copies": 2, "duplex": "sideways", "fromLater": {"a": [1]}});
    s.edit(|doc, _| {
        doc.settings.output.set(OutputKind::Print, Some(OutputParams(old.as_object().unwrap().clone())));
        Ok(())
    })
    .unwrap();
    let keep = json!(["duplex", "fromLater", "neverStored"]);
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": {"copies": 5}, "keep": keep})).unwrap();
    assert_eq!(stored(&mut s, "print"), json!({"copies": 5, "duplex": "sideways", "fromLater": {"a": [1]}}));
    // A value the settings have for a kept member is checked and not stored; left out of `keep`, the others go.
    let settings = json!({"duplex": "off", "collate": false, "fonts": "complete"});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings, "keep": ["duplex", "collate"]})).unwrap();
    assert_eq!(stored(&mut s, "print"), json!({"duplex": "sideways", "fonts": "complete"}));
    for refused in [
        json!({"kind": "print", "keep": ["duplex"]}),
        json!({"kind": "print", "settings": {"fromLater": 1}, "keep": ["fromLater"]}),
        json!({"kind": "print", "settings": {"duplex": "upward"}, "keep": ["duplex"]}),
    ] {
        assert!(s.execute("document.outputSettings", &refused).is_err(), "{refused}");
    }

    // PDF/X leaves the conversion into sRGB out, so the printer may handle the colors. Without the standard, which stays
    // as it is stored, these settings would be refused.
    let to_srgb = json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB});
    let whole = json!({"standard": "x4", "output": to_srgb, "colorManagement": {"handling": "printer"}});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": {"standard": "PDF/X-4", "output": to_srgb}})).unwrap();
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": whole, "keep": ["standard"]})).unwrap();
    assert_eq!(stored(&mut s, "print"), json!({"standard": "PDF/X-4", "output": to_srgb, "colorManagement": {"handling": "printer"}}));
}

/// `flatten: true` is refused wherever it is given. Stored with a document, where a file can hold it, it is 300 ppi, so the
/// document still prints and exports with its settings.
#[test]
fn a_stored_flatten_of_true_is_300_ppi() {
    use designcraft_doc::{OutputKind, OutputParams};
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "width": 120, "height": 120})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [20, 20, 90, 90]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
    s.execute("object.opacity", &json!({"ids": [id], "opacity": 0.5})).unwrap();
    for kind in ["print", "pdfExport"] {
        assert!(s.execute("document.outputSettings", &json!({"kind": kind, "settings": {"flatten": true}})).is_err(), "{kind}");
    }
    let jobs = ["file.print", "file.printSummary", "file.printLayout", "file.exportPdf"];
    for command in jobs {
        assert!(s.execute(command, &json!({"flatten": true, "dryRun": true})).is_err(), "{command}");
    }
    s.edit(|doc, _| {
        for kind in [OutputKind::Print, OutputKind::PdfExport] {
            doc.settings.output.set(kind, Some(OutputParams(json!({"flatten": true}).as_object().unwrap().clone())));
        }
        Ok(())
    })
    .unwrap();
    for command in jobs {
        let run = s.execute(command, &json!({"useDocumentSettings": true, "dryRun": true}));
        assert!(run.is_ok(), "{command}: {run:?}");
        assert!(s.execute(command, &json!({"useDocumentSettings": true, "flatten": true, "dryRun": true})).is_err(), "{command}");
    }
    assert!(pdf(&mut s, json!({"useDocumentSettings": true})) == pdf(&mut s, json!({"flatten": 300})));
    for kind in ["print", "pdfExport"] {
        assert_eq!(stored(&mut s, kind), json!({"flatten": 300}), "{kind}");
    }
}
