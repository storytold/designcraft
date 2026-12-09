use serde_json::{Value, json};
use std::sync::Arc;

use crate::Session;

fn document(family: &str, style: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":200,"pages":3,"facingPages":true,"margins":0})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect":[20,20,180,180],"content":"text","text":"Body"})).unwrap();
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.story_mut(designcraft_doc::StoryId(frame["story"].as_u64().unwrap())).unwrap().format_chars(0..4, |f| {
        f.over.font_family = Some(family.into());
        f.over.font_style = Some(style.into());
    });
    s
}

fn warnings(s: &mut Session, options: Value) -> Vec<String> {
    s.execute("file.exportPdf", &options).unwrap()["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn reports_substitute(family: &str, style: &str, prefix: &str) {
    let mut s = document(family, style);
    let w = warnings(&mut s, json!({}));
    let font: Vec<_> = w.iter().filter(|w| w.starts_with(prefix)).collect();
    assert_eq!(font.len(), 1, "{family} {style}: {w:?}");
    assert!(font[0].contains(family) && font[0].contains("(using "), "{w:?}");
    assert!(warnings(&mut s, json!({"pages":[2]})).is_empty(), "another spread draws no text");
}

#[test]
fn pdf_export_reports_a_missing_family() {
    reports_substitute("Missing Export Family", "Regular", "Missing font:");
}

#[test]
fn pdf_export_distinguishes_missing_family_substitutions_by_style() {
    let family = "Missing Export Family";
    let mut s = document(family, "Regular");
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.font_style = Some("Italic".into()));
    let inventory = s.execute("font.list", &json!({})).unwrap();
    let fonts: Vec<_> = inventory.as_array().unwrap().iter().filter(|f| f["family"] == family).collect();
    assert_eq!(fonts.len(), 2, "{inventory}");
    assert!(fonts.iter().all(|f| f["missing"] == true), "{inventory}");
    assert_eq!(fonts[0]["resolvedFamily"], fonts[1]["resolvedFamily"], "{inventory}");
    assert_ne!(fonts[0]["resolvedStyle"], fonts[1]["resolvedStyle"], "the substitutions use different faces: {inventory}");

    let w = warnings(&mut s, json!({}));
    let missing: Vec<_> = w.iter().filter(|w| w.starts_with("Missing font:")).collect();
    assert_eq!(missing.len(), 2, "distinct substituted faces must not be deduplicated: {w:?}");
    for f in fonts {
        let expected = format!(
            "Missing font: {} {} (using {} {})",
            family,
            f["style"].as_str().unwrap(),
            f["resolvedFamily"].as_str().unwrap(),
            f["resolvedStyle"].as_str().unwrap()
        );
        assert!(missing.iter().any(|w| **w == expected), "replacement face is reported: {expected}; {w:?}");
    }
}

#[test]
fn pdf_export_reports_a_missing_style() {
    reports_substitute("Source Serif 4", "Unavailable Export Style", "Missing font style:");
}

#[test]
fn pdf_export_reports_a_substituted_legacy_family_style() {
    reports_substitute("Source Serif 4 Semibold", "Regular", "Missing font style:");
}

#[test]
fn pdf_export_does_not_warn_for_available_faces() {
    for (family, style) in [("Source Serif 4", "Semibold"), ("Source Serif 4 (OTF)", "Semibold"), ("Source Sans 3", "Regular")] {
        let mut s = document(family, style);
        assert!(warnings(&mut s, json!({})).is_empty(), "{family} {style}");
    }
}

#[test]
fn pdf_font_warnings_follow_selected_pages_spreads_and_print_visibility() {
    let mut s = document("Missing Export Family", "Regular");
    // Move the frame from the cover to the right page of the facing spread.
    let id = {
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let it = Arc::make_mut(&mut d.spreads[0]).items.remove(0);
        let id = it.id;
        let x = d.spreads[1].pages[1].x;
        let mut it = (*it).clone();
        it.xf = designcraft_geom::Affine::translate((x, 0.0)) * it.xf;
        Arc::make_mut(&mut d.spreads[1]).items.push(Arc::new(it));
        id
    };
    assert!(warnings(&mut s, json!({"pages":[2]})).is_empty());
    assert_eq!(warnings(&mut s, json!({"pages":[2],"spreads":true})).len(), 1);
    assert_eq!(warnings(&mut s, json!({"pages":[3]})).len(), 1);
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.item_mut(id).unwrap().nonprinting = true;
    assert!(warnings(&mut s, json!({})).is_empty());
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let it = d.item_mut(id).unwrap();
    it.nonprinting = false;
    it.hidden = true;
    assert!(warnings(&mut s, json!({})).is_empty());
}

#[test]
fn pdf_font_warnings_include_drawn_notes_and_cells_without_repeated_summaries() {
    let mut s = document("Source Sans 3", "Regular");
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.insert_note(4, "Note", designcraft_doc::ParaFormat::default());
    Arc::make_mut(&mut st.notes[0]).text.format_chars(0..4, |f| f.over.font_family = Some("Missing Nested Family".into()));
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0].text.insert(0, "Cell");
    table.cells[0].text.format_chars(0..4, |f| f.over.font_family = Some("Missing Nested Family".into()));
    st.insert_table(0, table);
    let w = warnings(&mut s, json!({}));
    assert_eq!(w.iter().filter(|w| w.contains("Missing Nested Family")).count(), 1, "{w:?}");
}

#[test]
fn pdf_font_warnings_exclude_a_font_used_only_in_overset_text() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":200,"margins":0})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect":[20,20,180,40],"content":"text","text":"Body\nTail"})).unwrap();
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let sid = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
    d.story_mut(sid).unwrap().format_chars(5..9, |f| f.over.font_family = Some("Missing Overset Family".into()));
    let w = warnings(&mut s, json!({}));
    assert!(w.iter().any(|w| w.contains("not in the export")), "the tail must not fit: {w:?}");
    assert!(!w.iter().any(|w| w.contains("Missing Overset Family")), "a substitution not drawn is not reported: {w:?}");
}

#[test]
fn pdf_font_warnings_follow_composed_condition_and_deletion_visibility() {
    for deleted in [false, true] {
        for (family, style, prefix, marker) in [
            ("Missing Hidden Export Family", "Regular", "Missing font:", "Missing Hidden Export Family"),
            ("Source Sans 3", "Missing Hidden Export Style", "Missing font style:", "Missing Hidden Export Style"),
        ] {
            let mut s = document(family, style);
            let sid = {
                let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                let sid = *d.stories.keys().next().unwrap();
                d.story_mut(sid).unwrap().format_chars(0..2, |f| {
                    f.over.font_family = Some("Source Sans 3".into());
                    f.over.font_style = Some("Regular".into());
                });
                sid
            };
            let count = |warnings: &[String]| warnings.iter().filter(|w| w.starts_with(prefix) && w.contains(marker)).count();
            assert_eq!(count(&warnings(&mut s, json!({}))), 1, "visible source reports its substitution");
            {
                let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                if deleted {
                    d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
                } else {
                    d.conditions.push(designcraft_doc::Condition { name: "Hidden".into(), color: [0, 0, 0], visible: false });
                    d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.conditions = Some(vec!["Hidden".into()]));
                }
            }
            let w = warnings(&mut s, json!({}));
            let inventory = s.execute("font.list", &json!({})).unwrap();
            assert!(
                inventory.as_array().unwrap().iter().any(|f| f["family"] == family && f["style"] == style && f["characters"] == 2),
                "document font inventory still includes the hidden source: {inventory}"
            );
            let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
            let frame = &cs.frames[0];
            assert_eq!(frame.range.end, 4, "the composed source range still holds the undrawn suffix");
            assert!(frame.lines.iter().flat_map(|l| &l.glyphs).any(|g| g.byte < 2 && g.visible));
            assert!(!frame.lines.iter().flat_map(|l| &l.glyphs).any(|g| g.byte >= 2 && g.visible), "composition does not draw the suffix");
            assert_eq!(count(&w), 0, "an undrawn font must not produce an export warning: {w:?}");
            {
                let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                if deleted {
                    d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.change = Some(designcraft_doc::ChangeMark::None));
                } else {
                    // Any visible condition keeps the run shown, even with another condition hidden.
                    d.conditions.push(designcraft_doc::Condition { name: "Shown".into(), color: [0, 0, 0], visible: true });
                    d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.conditions = Some(vec!["Hidden".into(), "Shown".into()]));
                }
            }
            assert_eq!(count(&warnings(&mut s, json!({}))), 1, "restored and partly visible runs still report their substitution");
        }
    }
}
