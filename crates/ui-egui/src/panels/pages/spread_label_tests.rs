use serde_json::json;

use super::flow::flow;
use super::*;

/// Create a facing-page document for section navigation tests.
fn app() -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"facingPages": true, "pages": 9})).unwrap();
    app
}

/// Read the label displayed for each document spread.
fn labels(app: &DesignApp) -> Vec<String> {
    let doc = app.session.doc().unwrap().doc.clone();
    (0..doc.spreads.len()).map(|si| spread_label(app, &doc, doc.first_page_of_spread(si), doc.spreads[si].pages.len())).collect()
}

/// Section boundaries split a spread label instead of implying continuous numbering.
#[test]
fn spreads_are_labelled_as_indesign_labels_them() {
    // Chris Nielsen's "Numbering Page Sections": sections starting at 1 on pages 3 and 7,
    // the second in letters, label their spreads "2, 1" and "4, A".
    let mut app = app();
    assert_eq!(labels(&app), ["1", "2–3", "4–5", "6–7", "8–9"]);
    app.run("layout.section", json!({"page": 3, "startNumber": 1})).unwrap();
    app.run("layout.section", json!({"page": 7, "startNumber": 1, "style": "upperLetters"})).unwrap();
    assert_eq!(labels(&app), ["1", "2, 1", "2–3", "4, A", "B–C"]);
    // Absolute numbering: positions, always a range.
    app.session.prefs.absolute_page_numbers = true;
    assert_eq!(labels(&app), ["1", "2–3", "4–5", "6–7", "8–9"]);
}

/// Bound right to left, a spread's label follows the document's reading order: the left
/// page first ("3–2", not "2–3"), and a section inside a spread lists its pages left to
/// right. Left-to-right labels are unchanged. A spread of more pages, drawn in document
/// order, lists its names in that order, apart while a section still starts inside it.
#[test]
fn rtl_binding_labels_spreads_in_visual_left_to_right_order() {
    let mut app = app();
    assert_eq!(labels(&app), ["1", "2–3", "4–5", "6–7", "8–9"]);
    app.run("layout.documentSetup", json!({"binding": "rightToLeft"})).unwrap();
    assert_eq!(labels(&app), ["1", "3–2", "5–4", "7–6", "9–8"]);
    app.run("layout.section", json!({"page": 3, "startNumber": 1})).unwrap();
    let got = labels(&app);
    assert_eq!(got[1], "1, 2");
    assert_eq!(got[2], "3–2");
    app.run("layout.pages.toSpread", json!({"page": 4, "spread": 1})).unwrap();
    // Three pages, drawn in document order: 2, 3 and 4 are numbered 2, 1 and 2, and the
    // section that starts on page 3 stays inside the spread, so the names stay apart.
    assert_eq!(labels(&app)[1], "2, 1, 2");
}

/// #4937: a label's middle is the middle of its spread's thumbnails, also for a page that stands alone beside the
/// spine.
#[test]
fn a_label_stands_under_the_middle_of_its_spread() {
    let mut app = app();
    app.run("layout.pages.toSpread", json!({"page": 4, "spread": 1})).unwrap();
    for binding in ["leftToRight", "rightToLeft"] {
        app.run("layout.documentSetup", json!({"binding": binding})).unwrap();
        let doc = app.session.doc().unwrap().doc.clone();
        let sizes: Vec<usize> = doc.spreads.iter().map(|sp| sp.pages.len()).collect();
        assert!(sizes.contains(&1) && sizes.contains(&2) && sizes.contains(&3), "{sizes:?}");
        for vertical in [true, false] {
            let (width, scale) = (260.0, 0.1);
            for cell in flow(&doc, 0..doc.spreads.len(), (scale, 20.0), width, 4.0, vertical).cells {
                let sp = &doc.spreads[cell.si];
                let edge = |x: f64| cell.spine + (x - sp.spine_x()) as f32 * scale;
                let left = sp.pages.iter().map(|pg| edge(pg.x)).fold(f32::INFINITY, f32::min);
                let right = sp.pages.iter().map(|pg| edge(pg.x + pg.width)).fold(f32::NEG_INFINITY, f32::max);
                let case = format!("{binding}, vertical {vertical}, spread {}: {left}..{right}, label {}", cell.si, cell.label_x);
                assert!((cell.label_x - (left + right) / 2.0).abs() < 0.01, "{case}");
            }
        }
    }
}
