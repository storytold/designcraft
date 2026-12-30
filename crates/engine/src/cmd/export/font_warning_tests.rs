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
fn pdf_font_warnings_exclude_text_on_hidden_spreads() {
    let family = "Missing Hidden Spread Export Family";
    let mut s = document(family, "Regular");
    assert!(warnings(&mut s, json!({})).iter().any(|w| w.contains(family)), "the visible cover uses the missing font");
    s.execute("layout.spreadVisibility", &json!({"pages":[1],"hidden":true})).unwrap();
    for (p, pages) in [(json!({}), 2), (json!({"pages":[1,2]}), 1), (json!({"pages":[1,2],"spreads":true}), 1)] {
        let r = s.execute("file.exportPdf", &p).unwrap();
        assert_eq!(r["pages"], pages, "{p}");
        assert_eq!(r["skippedHidden"], 1, "{p}");
        assert!(!r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains(family))), "{p}: {}", r["warnings"]);
    }
    let err = s.execute("file.exportPdf", &json!({"pages":[1]})).unwrap_err();
    assert!(err.to_string().contains("hidden spread"), "{err}");
    s.execute("layout.spreadVisibility", &json!({"pages":[1],"hidden":false})).unwrap();
    assert!(warnings(&mut s, json!({})).iter().any(|w| w.contains(family)), "showing the spread restores its warning");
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

fn character_style(d: &mut designcraft_doc::Document, name: &str, chars: designcraft_doc::CharAttrs) {
    d.styles_mut().character.push(designcraft_doc::CharacterStyle { name: name.into(), based_on: None, chars, shortcut: String::new() });
}

#[test]
fn pdf_font_warnings_use_composed_overlay_fonts_and_visibility() {
    for overlay in 0..3 {
        let family = "Missing Overlay Export Family";
        let mut s = document("Source Sans 3", "Regular");
        let sid = {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            character_style(d, "Export overlay", designcraft_doc::CharAttrs { font_family: Some(family.into()), ..Default::default() });
            let sid = *d.stories.keys().next().unwrap();
            // Direct font overrides take precedence over overlays; let the overlay supply it.
            d.story_mut(sid).unwrap().format_chars(0..4, |f| {
                f.over.font_family = None;
                f.over.font_style = None;
            });
            let p = &mut d.story_mut(sid).unwrap().paras[0].para;
            match overlay {
                0 => p.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "Export overlay".into(), pattern: "Body".into() }]),
                1 => {
                    p.nested_styles = Some(vec![designcraft_doc::NestedStyle {
                        style: "Export overlay".into(),
                        through: true,
                        count: 4,
                        until: designcraft_doc::NestedUntil::Characters,
                    }])
                }
                _ => p.nested_line_styles = Some(vec![designcraft_doc::NestedLineStyle { style: "Export overlay".into(), lines: 1 }]),
            }
            sid
        };
        let w = warnings(&mut s, json!({}));
        assert_eq!(w.iter().filter(|w| w.contains(family)).count(), 1, "the effective overlay font is reported: {w:?}");
        let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
        let g = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).find(|g| g.visible && g.byte == 0).unwrap();
        assert_eq!(cs.styles[g.style as usize].requested_family, family);
        assert_ne!(g.face.family, family, "requested identity survives fallback");
        {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            d.conditions.push(designcraft_doc::Condition { name: "Hidden overlay".into(), color: [0, 0, 0], visible: false });
            d.styles_mut().character.iter_mut().find(|st| st.name == "Export overlay").unwrap().chars.conditions =
                Some(vec!["Hidden overlay".into()]);
        }
        let w = warnings(&mut s, json!({}));
        assert!(!w.iter().any(|w| w.contains(family)), "an overlay can also hide its font use: {w:?}");
    }
}

#[test]
fn pdf_font_warnings_include_generated_bullet_and_number_font_requests() {
    for label in 0..3 {
        let family = "Missing Label Export Family";
        let mut s = document("Source Sans 3", "Regular");
        let sid = {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            character_style(d, "Export label", designcraft_doc::CharAttrs { font_family: Some(family.into()), ..Default::default() });
            let sid = *d.stories.keys().next().unwrap();
            let p = &mut d.story_mut(sid).unwrap().paras[0].para;
            p.list_type = Some(if label == 2 { designcraft_doc::ListType::Numbers } else { designcraft_doc::ListType::Bullets });
            match label {
                0 => {
                    p.bullet_font = Some(family.into());
                    p.bullet_font_style = Some("Regular".into());
                }
                1 => p.bullet_char_style = Some("Export label".into()),
                _ => p.number_char_style = Some("Export label".into()),
            }
            sid
        };
        let w = warnings(&mut s, json!({}));
        assert_eq!(w.iter().filter(|w| w.contains(family)).count(), 1, "generated labels use their requested fonts: {w:?}");
        let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
        let labels: Vec<_> = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && g.list_label).collect();
        assert!(!labels.is_empty());
        assert!(labels.iter().all(|g| cs.styles[g.style as usize].requested_family == family));
        assert!(labels.iter().all(|g| g.len == 0), "there is no source font run to tally for these labels");
        assert!(warnings(&mut s, json!({"pages":[2]})).is_empty(), "unexported labels do not warn");
    }
}

#[test]
fn pdf_font_warnings_use_the_composite_entry_of_generated_note_numbers() {
    let family = "Missing Note Digits Export Family";
    let mut s = document("Source Sans 3", "Regular");
    {
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        d.styles_mut().composite_fonts.push(designcraft_doc::cjk::CompositeFont {
            name: "Export note composite".into(),
            entries: vec![
                designcraft_doc::cjk::CompositeFontEntry { family: "Source Sans 3".into(), style: "Regular".into(), ..Default::default() },
                designcraft_doc::cjk::CompositeFontEntry {
                    characters: "0123456789".into(),
                    family: family.into(),
                    style: "Regular".into(),
                    ..Default::default()
                },
            ],
        });
        character_style(
            d,
            "Export note reference",
            designcraft_doc::CharAttrs { font_family: Some("Export note composite".into()), ..Default::default() },
        );
        d.footnote_options.ref_char_style = "Export note reference".into();
        let sid = *d.stories.keys().next().unwrap();
        let story = d.story_mut(sid).unwrap();
        story.insert_note(4, "Note", Default::default());
        let end = story.text.len();
        story.format_chars(0..end, |f| {
            f.over.font_family = None;
            f.over.font_style = None;
        });
    }
    let w = warnings(&mut s, json!({}));
    assert_eq!(
        w.iter().filter(|w| w.contains(family)).count(),
        1,
        "the drawn digit's entry, not its private-use source marker, selects the font: {w:?}"
    );
    assert!(!w.iter().any(|w| w.contains("Missing font: Export note composite")), "the composite name is not an installed family: {w:?}");
}

#[test]
fn pdf_font_warnings_keep_different_requests_that_share_a_fallback_face() {
    let mut s = document("Export Missing A", "Regular");
    let sid = {
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let sid = *d.stories.keys().next().unwrap();
        d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.font_family = Some("Export Missing B".into()));
        sid
    };
    let w = warnings(&mut s, json!({}));
    for family in ["Export Missing A", "Export Missing B"] {
        assert_eq!(w.iter().filter(|w| w.contains(family)).count(), 1, "distinct requested fonts must remain distinct: {w:?}");
    }
    let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
    let at = |byte| cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).find(|g| g.visible && g.byte == byte).unwrap();
    let (a, b) = (at(0), at(2));
    assert_eq!(a.face.id(), b.face.id(), "both requests resolve to the same face");
    assert_ne!(cs.styles[a.style as usize].requested_family, cs.styles[b.style as usize].requested_family);
}

#[test]
fn pdf_font_warnings_keep_custom_and_inherited_annotation_font_requests() {
    for ruby in [false, true] {
        for (family, style) in [("Missing Annotation Export Family", ""), ("Source Sans 3", "Missing Annotation Export Style"), ("", "")] {
            let mut s = document("Source Sans 3", "Regular");
            let sid = {
                let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                let sid = *d.stories.keys().next().unwrap();
                d.story_mut(sid).unwrap().format_chars(0..4, |f| {
                    if ruby {
                        f.over.ruby = Some("1234".into());
                        f.over.ruby_font = Some(family.into());
                        f.over.ruby_font_style = Some(style.into());
                    } else {
                        f.over.kenten = Some(true);
                        f.over.kenten_kind = Some(designcraft_doc::cjk_settings::KentenKind::Custom);
                        f.over.kenten_character = Some(".".into());
                        f.over.kenten_font = Some(family.into());
                        f.over.kenten_font_style = Some(style.into());
                    }
                });
                sid
            };
            let w = warnings(&mut s, json!({}));
            if family.is_empty() {
                assert!(w.is_empty(), "inherited available requests remain available: ruby={ruby}, {w:?}");
            } else {
                let marker = if style.is_empty() { family } else { style };
                assert_eq!(w.iter().filter(|w| w.contains(marker)).count(), 1, "the annotation's actual request is reported: ruby={ruby}, {w:?}");
            }
            let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
            let marks: Vec<_> = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && g.len == 0).collect();
            assert!(!marks.is_empty(), "the PDF has composed annotation glyphs: ruby={ruby}");
            for g in marks {
                let request = &cs.styles[g.style as usize];
                assert_eq!(request.requested_family, if family.is_empty() { "Source Sans 3" } else { family });
                assert_eq!(request.requested_style, if style.is_empty() { "Regular" } else { style });
                if family.starts_with("Missing") {
                    assert_ne!(g.face.family, request.requested_family, "requested identity survives fallback");
                }
            }
        }
    }
}

fn sheet_ink(s: &Session, sid: designcraft_doc::StoryId) -> std::collections::BTreeMap<String, designcraft_geom::Rect> {
    use designcraft_geom::Shape as _;
    let d = &s.doc().unwrap().doc;
    let cs = s.cache.get(d, sid, None);
    let frame = &cs.frames[0];
    let item = d.item(frame.frame).unwrap();
    let mut out = std::collections::BTreeMap::<String, designcraft_geom::Rect>::new();
    let mut add = |style: u32, bounds: designcraft_geom::Rect| {
        let family = cs.styles[style as usize].requested_family.clone();
        out.entry(family).and_modify(|r| *r = r.union(bounds)).or_insert(bounds);
    };
    if let designcraft_doc::Content::Text(tf) = &item.content
        && let Some(path_type) = &tf.options.path
    {
        let path = if item.corners.is_none() { item.path.to_bezpath() } else { designcraft_geom::corners::apply(&item.path, &item.corners) };
        for (style, ink) in designcraft_compose::path_glyphs(&cs, frame, &path, path_type) {
            add(style, item.xf.transform_rect_bbox(ink.bounding_box()));
        }
    } else {
        let xf = item.xf * d.text_local(item);
        for line in &frame.lines {
            for g in &line.glyphs {
                if let Some(ink) = designcraft_pdf::glyph_ink_bounds(g, &cs.styles[g.style as usize], line.baseline, frame.vertical) {
                    add(g.style, xf.transform_rect_bbox(ink));
                }
            }
        }
    }
    out
}

#[test]
fn pdf_font_warnings_clip_crossing_transformed_text_and_keep_partial_ink_and_bleed() {
    use designcraft_geom::{Affine, Vec2};
    for vertical in [false, true] {
        for angle in [0.0, 0.25] {
            for skew in [0.0, 20.0] {
                let mut s = document("Missing Sheet A", "Regular");
                let (sid, item, original) = {
                    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                    d.settings.bleed = [100.0; 4];
                    let sid = *d.stories.keys().next().unwrap();
                    let story = d.story_mut(sid).unwrap();
                    story.insert(4, "\nTail");
                    story.vertical = vertical;
                    story.format_chars(0..9, |f| {
                        f.over.leading = Some(designcraft_doc::Leading::Points(40.0));
                        f.over.skew = Some(skew);
                    });
                    story.format_chars(5..9, |f| f.over.font_family = Some("Missing Sheet B".into()));
                    let item = d.spreads[0].items[0].id;
                    let it = d.item_mut(item).unwrap();
                    it.xf = Affine::rotate(angle) * it.xf;
                    (sid, item, it.xf)
                };
                let ink = sheet_ink(&s, sid);
                let (a, b) = (ink["Missing Sheet A"], ink["Missing Sheet B"]);
                // Horizontal lines progress down; vertical columns progress left. Cut in the
                // real ink gap, not at an assumed glyph origin or fixed font measurement.
                let (outside, partial) = if b.y0 > a.y1 {
                    (Vec2::new(0.0, 200.0 - (a.y1 + b.y0) / 2.0), Vec2::new(0.0, 200.0 - b.center().y))
                } else {
                    assert!(b.x1 < a.x0, "separate composed columns: {a:?}, {b:?}");
                    (Vec2::new(-(b.x1 + a.x0) / 2.0, 0.0), Vec2::new(-b.center().x, 0.0))
                };
                Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(item).unwrap().xf = Affine::translate(outside) * original;
                let w = warnings(&mut s, json!({"pages":[1],"bleed":false}));
                assert!(w.iter().any(|w| w.contains("Missing Sheet A")), "visible crossing-frame text still warns: {w:?}");
                assert!(!w.iter().any(|w| w.contains("Missing Sheet B")), "wholly off-sheet text does not warn: {w:?}");
                let w = warnings(&mut s, json!({"pages":[1],"bleed":true}));
                assert!(w.iter().any(|w| w.contains("Missing Sheet B")), "the actual bleed clip includes it: {w:?}");
                Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(item).unwrap().xf = Affine::translate(partial) * original;
                let w = warnings(&mut s, json!({"pages":[1],"bleed":false}));
                assert!(w.iter().any(|w| w.contains("Missing Sheet B")), "partially clipped glyph ink is retained: {w:?}");
            }
        }
    }
}

#[test]
fn pdf_font_warnings_use_sheet_selection_for_crossing_body_and_path_text() {
    use designcraft_geom::Affine;
    for on_path in [false, true] {
        let mut s = document("Missing Sheet A", "Regular");
        let (sid, item) = {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            d.settings.bleed = [20.0; 4];
            let sid = *d.stories.keys().next().unwrap();
            d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.font_family = Some("Missing Sheet B".into()));
            let item = d.spreads[0].items[0].id;
            if on_path && let designcraft_doc::Content::Text(tf) = &mut d.item_mut(item).unwrap().content {
                tf.options.path = Some(Default::default());
            }
            let moved = Arc::make_mut(&mut d.spreads[0]).items.remove(0);
            Arc::make_mut(&mut d.spreads[1]).items.push(moved);
            (sid, item)
        };
        let ink = sheet_ink(&s, sid);
        let (a, b) = (ink["Missing Sheet A"], ink["Missing Sheet B"]);
        assert!(a.x1 < b.x0, "the font groups have an ink gap: {a:?}, {b:?}");
        {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let gutter = d.spreads[1].pages[0].bounds().x1;
            let it = d.item_mut(item).unwrap();
            it.xf = Affine::translate((gutter - (a.x1 + b.x0) / 2.0, 0.0)) * it.xf;
        }
        let w = warnings(&mut s, json!({"pages":[2],"bleed":false}));
        assert!(w.iter().any(|w| w.contains("Missing Sheet A")), "left-page ink: path={on_path}, {w:?}");
        assert!(!w.iter().any(|w| w.contains("Missing Sheet B")), "right-page-only ink: path={on_path}, {w:?}");
        let w = warnings(&mut s, json!({"pages":[2],"spreads":true,"bleed":false}));
        assert!(w.iter().any(|w| w.contains("Missing Sheet A")) && w.iter().any(|w| w.contains("Missing Sheet B")), "spread shows both: {w:?}");
        let w = warnings(&mut s, json!({"pages":[2],"bleed":true}));
        assert!(w.iter().any(|w| w.contains("Missing Sheet B")), "inside bleed crosses the gutter: {w:?}");
        let w = warnings(&mut s, json!({"pages":[3],"bleed":false}));
        assert!(!w.iter().any(|w| w.contains("Missing Sheet A")) && w.iter().any(|w| w.contains("Missing Sheet B")), "right sheet: {w:?}");
    }
}

#[test]
fn pdf_font_warnings_clip_stroked_ink_and_keep_the_doubled_behind_fill_extent() {
    use designcraft_geom::Affine;
    for skew in [0.0, 20.0] {
        let mut s = document("Missing Sheet Stroke", "Regular");
        let (sid, item, original) = {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let sid = *d.stories.keys().next().unwrap();
            d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.skew = Some(skew));
            let item = d.spreads[0].items[0].id;
            (sid, item, d.item(item).unwrap().xf)
        };
        let fill = sheet_ink(&s, sid)["Missing Sheet Stroke"];
        Arc::make_mut(&mut s.doc_mut().unwrap().doc).story_mut(sid).unwrap().format_chars(0..4, |f| {
            f.over.stroke = Some("[Black]".into());
            f.over.stroke_weight = Some(8.0);
        });
        for (edge, behind, shown) in [(-20.0, false, false), (-2.0, false, true), (-6.0, false, false), (-6.0, true, true)] {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            d.item_mut(item).unwrap().xf = Affine::translate((edge - fill.x1, 0.0)) * original;
            d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.stroke_behind_fill = Some(behind));
            let w = warnings(&mut s, json!({"pages":[1],"bleed":false}));
            assert_eq!(
                w.iter().any(|w| w.contains("Missing Sheet Stroke")),
                shown,
                "fill is outside; the actual centered/doubled PDF stroke decides visibility: skew={skew}, edge={edge}, behind={behind}, {w:?}"
            );
        }
    }
}

#[test]
fn pdf_font_warnings_keep_linked_frames_separate_when_reusing_the_style_table() {
    use designcraft_doc::{ParaFormat, SpreadRef, story::FRAME_BREAK};
    use designcraft_geom::Rect;

    let mut s = document("Missing Cover Face", "Regular");
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let sid = *d.stories.keys().next().unwrap();
    let cover = d.story(sid).unwrap().frames[0];
    let layer = d.layers[0].id;
    let (next, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(20.0, 20.0, 180.0, 180.0), layer, "", ParaFormat::default()).unwrap();
    d.thread(cover, next).unwrap();
    let story = d.story_mut(sid).unwrap();
    story.insert(4, &format!("{FRAME_BREAK}Tail"));
    let end = story.text.len();
    story.format_chars(end - 4..end, |f| f.over.font_family = Some("Missing Tail Face".into()));

    let all = warnings(&mut s, json!({}));
    assert!(all.iter().any(|w| w.contains("Missing Cover Face")) && all.iter().any(|w| w.contains("Missing Tail Face")), "{all:?}");
    let cover = warnings(&mut s, json!({"pages":[1]}));
    assert!(cover.iter().any(|w| w.contains("Missing Cover Face")) && !cover.iter().any(|w| w.contains("Missing Tail Face")), "{cover:?}");
}
