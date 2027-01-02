//! Text frame auto-size: frames fit their text after edits, in the same undo step, and on import.

use designcraft_doc::{AutoSize, ItemId, StoryId};
use designcraft_geom::{Point, Rect};
use serde_json::{Value, json};

use crate::Session;

const LONG: &str = "Auto-sized frames grow as the text gets longer and shrink again when it is deleted, \
                    so the frame always fits its text exactly, line after line after line.";

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

/// A text frame with the caret in it and the given auto-size options: (frame, story).
fn frame(s: &mut Session, rect: [f64; 4], opts: Value) -> (ItemId, StoryId) {
    let r = s.execute("frame.create", &json!({"rect": rect, "content": "text"})).unwrap();
    let (id, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
    let mut p = opts;
    p["ids"] = json!([id]);
    s.execute("object.textFrameOptions", &p).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    (ItemId(id), StoryId(sid))
}

fn bounds(s: &Session, id: ItemId) -> Rect {
    s.doc().unwrap().doc.item(id).unwrap().bounds()
}

fn overset(s: &Session, sid: StoryId) -> bool {
    designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default()).is_overset()
}

fn clear(s: &mut Session, sid: StoryId) {
    let len = s.doc().unwrap().doc.story(sid).unwrap().text.len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": len})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
}

#[test]
fn height_only_grows_and_shrinks_from_the_top() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], json!({"autoSize": "heightOnly", "autoSizeReference": "topCenter"}));
    let empty = bounds(&s, id);
    assert!(empty.height() > 5.0 && empty.height() < 20.0, "an empty frame keeps one line: {empty:?}");
    s.execute("text.insert", &json!({"text": LONG})).unwrap();
    let full = bounds(&s, id);
    assert!(full.height() > 40.0, "{full:?}");
    assert!((full.y0 - 36.0).abs() < 1e-6 && (full.x0 - 36.0).abs() < 1e-6 && (full.width() - 150.0).abs() < 1e-6);
    assert!(!overset(&s, sid));
    // Exact fit: a hair shorter and the last line no longer fits.
    let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
    let ft = cs.frame(id).unwrap();
    assert!((ft.content_height - full.height()).abs() < 0.05, "{} vs {}", ft.content_height, full.height());
    clear(&mut s, sid);
    let after = bounds(&s, id);
    assert!((after.height() - empty.height()).abs() < 1e-6 && (after.y0 - 36.0).abs() < 1e-6, "{after:?}");
}

#[test]
fn bottom_reference_keeps_the_bottom_edge() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 300.0, 186.0, 320.0], json!({"autoSize": "heightOnly", "autoSizeReference": "bottomLeft"}));
    let y1 = bounds(&s, id).y1;
    assert!((y1 - 320.0).abs() < 1e-6);
    s.execute("text.insert", &json!({"text": LONG})).unwrap();
    let b = bounds(&s, id);
    assert!((b.y1 - 320.0).abs() < 1e-6 && b.y0 < 290.0, "{b:?}");
    assert!(!overset(&s, sid));
}

#[test]
fn width_only_with_no_line_breaks_widens_to_the_longest_line() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 56.0, 120.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    s.execute("text.insert", &json!({"text": "Short\nA much longer second line"})).unwrap();
    let b = bounds(&s, id);
    assert!(b.width() > 100.0 && (b.x0 - 36.0).abs() < 1e-6 && (b.height() - 84.0).abs() < 1e-6, "{b:?}");
    let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
    assert_eq!(cs.line_count(), 2, "each paragraph stays on one line");
    assert!(!cs.is_overset());
}

/// The paragraph's indents are part of the width a line needs: a Width Only frame fitted to the
/// ink alone breaks the line it was fitted to (a headline with a left indent).
#[test]
fn width_only_counts_the_paragraph_indents() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 56.0, 120.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    s.execute("type.para", &json!({"attrs": {"leftIndent": 40, "rightIndent": 10}})).unwrap();
    s.execute("text.insert", &json!({"text": "Indented headline words"})).unwrap();
    let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
    assert_eq!(cs.line_count(), 1, "the line it was fitted to stays one line");
    assert!(!cs.is_overset());
    let glyphs = &cs.frames[0].lines[0].glyphs;
    let ink = glyphs.iter().map(|g| g.x + g.adv).fold(f64::NEG_INFINITY, f64::max) - glyphs.iter().map(|g| g.x).fold(f64::INFINITY, f64::min);
    assert!(bounds(&s, id).width() >= ink + 50.0 - 1e-6, "{:?} vs ink {ink}", bounds(&s, id));
}

/// The lines beside a drop cap are indented by it, so a Width Only frame fitted to a line set
/// beside the cap must leave room for the cap too.
#[test]
fn width_only_counts_the_drop_cap_beside_a_later_line() {
    let mut s = session();
    let (_, sid) = frame(&mut s, [36.0, 36.0, 56.0, 120.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    s.execute("type.para", &json!({"attrs": {"dropCapLines": 3, "dropCapChars": 1}})).unwrap();
    s.execute("text.insert", &json!({"text": "Ab\u{2028}the much longer second line"})).unwrap();
    let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
    assert!(cs.frames[0].lines[0].drop_cap.is_some(), "the paragraph has its drop cap");
    assert_eq!(cs.line_count(), 2, "the line beside the drop cap it was fitted to stays one line");
    assert!(!cs.is_overset());
}

/// A negative left indent brings the lines beside a drop cap back toward the margin, so the frame
/// fitted to them is narrower, not as wide as with no indent.
#[test]
fn width_only_beside_a_drop_cap_follows_a_negative_left_indent() {
    let width = |indent: f64| {
        let mut s = session();
        let (id, sid) =
            frame(&mut s, [36.0, 36.0, 56.0, 120.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
        s.execute("type.para", &json!({"attrs": {"dropCapLines": 3, "dropCapChars": 1}})).unwrap();
        s.execute("text.insert", &json!({"text": "Ab\u{2028}the much longer second line"})).unwrap();
        // No command sets a negative indent; an import can. The next edit fits the frame again.
        s.edit(|d, _| {
            for pf in &mut d.story_mut(sid).unwrap().paras {
                pf.para.left_indent = Some(indent);
            }
            Ok(())
        })
        .unwrap();
        s.execute("text.insert", &json!({"text": "!"})).unwrap();
        bounds(&s, id).width()
    };
    let (plain, pulled) = (width(0.0), width(-20.0));
    assert!(pulled < plain - 10.0, "{pulled} vs {plain}");
}

#[test]
fn minimum_height_is_respected() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], json!({"autoSize": "heightOnly", "useMinimumHeight": true, "minimumHeight": 72}));
    assert!((bounds(&s, id).height() - 72.0).abs() < 1e-6);
    s.execute("text.insert", &json!({"text": format!("{LONG} {LONG} {LONG}")})).unwrap();
    assert!(bounds(&s, id).height() > 72.0);
    clear(&mut s, sid);
    assert!((bounds(&s, id).height() - 72.0).abs() < 1e-6);
}

#[test]
fn one_undo_restores_text_and_size() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], json!({"autoSize": "heightOnly"}));
    let before = bounds(&s, id);
    s.execute("text.insert", &json!({"text": LONG})).unwrap();
    assert!(bounds(&s, id).height() > before.height());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "");
    assert_eq!(bounds(&s, id), before);
}

#[test]
fn rotated_frame_keeps_its_reference_point_in_place() {
    let mut s = session();
    let (id, _) = frame(&mut s, [100.0, 100.0, 250.0, 120.0], json!({"autoSize": "heightOnly", "autoSizeReference": "topLeft"}));
    s.execute("transform.rotate", &json!({"angle": 30, "ids": [id.0]})).unwrap();
    let corner = |s: &Session| {
        let it = s.doc().unwrap().doc.item(id).unwrap().clone();
        let r = it.inner_bounds();
        (it.xf * Point::new(r.x0, r.y0), r)
    };
    let (p0, r0) = corner(&s);
    s.execute("text.insert", &json!({"text": LONG})).unwrap();
    let (p1, r1) = corner(&s);
    assert!(r1.height() > r0.height() + 20.0);
    assert!((p1 - p0).hypot() < 1e-6, "{p0:?} → {p1:?}");
}

#[test]
fn a_threaded_frame_before_the_last_does_not_auto_size() {
    let mut s = session();
    let (a, sid) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], json!({"autoSize": "heightOnly"}));
    let b = s.execute("frame.create", &json!({"rect": [36.0, 200.0, 186.0, 260.0], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.edit(|d, _| Ok(d.thread(a, ItemId(b))?)).unwrap();
    // Setting it up resized `a` while it was alone; from now on it keeps its size.
    let h = bounds(&s, a).height();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": format!("{LONG} {LONG}")})).unwrap();
    assert!((bounds(&s, a).height() - h).abs() < 1e-6);
}

#[test]
fn opening_leaves_auto_size_frames_as_they_are() {
    // A 36 pt label in a frame 0.8 × its size tall: overset until an edit fits it.
    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [36.0, 36.0, 300.0, 64.8], "content": "text"})).unwrap();
    let (id, sid) = (ItemId(r["id"].as_u64().unwrap()), StoryId(r["story"].as_u64().unwrap()));
    let orig = bounds(&s, id);
    s.execute("text.insert", &json!({"text": "Brand Bible"})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 11})).unwrap();
    s.execute("type.char", &json!({"attrs": {"size": 36}})).unwrap();
    // Set the option without running a command, as a file written elsewhere would have it.
    s.edit(|d, _| {
        if let Some(tf) = d.item_mut(id).and_then(designcraft_doc::Item::text_frame_mut) {
            tf.options.auto_size = AutoSize::HeightOnly;
            tf.options.auto_size_ref = 1;
        }
        Ok(())
    })
    .unwrap();
    assert!(overset(&s, sid));
    let idml = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].clone();
    s.execute("file.openIdml", &json!({"base64": idml, "name": "labels.idml"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let (fid, story) = d.stories.values().find(|st| st.text == "Brand Bible").map(|st| (st.frames[0], st.id)).unwrap();
    let b = bounds(&s, fid);
    assert!((b.height() - orig.height()).abs() < 1e-3 && (b.y0 - orig.y0).abs() < 1e-3, "{b:?}");
    assert!(overset(&s, story));
    // The first edit to the story fits the frame.
    s.execute("text.select", &json!({"story": story.0, "anchor": 11, "focus": 11})).unwrap();
    s.execute("text.insert", &json!({"text": "!"})).unwrap();
    assert!(!overset(&s, story));
    let b = bounds(&s, fid);
    assert!(b.height() > 36.0 && (b.y0 - orig.y0).abs() < 1e-3, "{b:?}");
}

#[test]
fn idml_keeps_the_auto_size_options() {
    let mut s = session();
    let opts = json!({"autoSize": "heightAndWidth", "autoSizeReference": "bottomRight", "useMinimumHeight": true, "minimumHeight": 30,
        "useMinimumWidth": true, "minimumWidth": 40, "noLineBreaks": true});
    let (id, _) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], opts);
    let d = &s.doc().unwrap().doc;
    let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(d)).unwrap();
    let options = |d: &designcraft_doc::Document, id: ItemId| d.item(id).and_then(|i| i.text_frame()).map(|t| t.options.clone());
    let a = options(d, id).unwrap();
    let b = back.stories.values().next().and_then(|st| options(&back, st.frames[0])).unwrap();
    assert_eq!(a.auto_size_ref, 8);
    assert_eq!(
        (
            b.auto_size,
            b.auto_size_ref,
            b.auto_size_use_min_height,
            b.auto_size_min_height,
            b.auto_size_use_min_width,
            b.auto_size_min_width,
            b.auto_size_no_line_breaks
        ),
        (a.auto_size, a.auto_size_ref, true, 30.0, true, 40.0, true)
    );
}

#[test]
fn fit_frame_to_content_leaves_an_auto_size_frame_as_auto_size_set_it() {
    let mut s = session();
    let (id, _) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], json!({"autoSize": "heightOnly"}));
    s.execute("text.insert", &json!({"text": LONG})).unwrap();
    let fitted = bounds(&s, id);
    s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.fit", &json!({"ids": [id.0], "mode": "fitFrameToContent"})).unwrap();
    assert_eq!(bounds(&s, id), fitted);
}

/// Mixed right-to-left and left-to-right paragraphs, as in the report of #5204.
const MIXED: &str = "مرحبا بكم في المكتبة العامة اليوم.\nWelcome to the public library, open every day until late.\n\
                     يمكنك استعارة ثلاثة كتب with one library card في كل زيارة.\nPlease return the books on time.";

/// A frame holding `text` whose shape or stroke `style` sets, without auto-size: (frame, story).
fn styled_frame(s: &mut Session, text: &str, (command, style): (&str, Value)) -> (ItemId, StoryId) {
    let shape = if command == "ellipse" { "ellipse" } else { "rectangle" };
    let rect = [50.0, 50.0, 300.0, 90.0];
    let r = s.execute("frame.create", &json!({"rect": rect, "shape": shape, "content": "text", "text": text})).unwrap();
    let id = r["id"].as_u64().unwrap();
    if command != "ellipse" {
        let mut p = style;
        p["ids"] = json!([id]);
        s.execute(command, &p).unwrap();
    }
    (ItemId(id), StoryId(r["story"].as_u64().unwrap()))
}

fn styles() -> [(&'static str, Value); 4] {
    [
        ("object.cornerOptions", json!({"shape": "rounded", "size": 8})),
        ("object.cornerOptions", json!({"shape": "bevel", "size": 20})),
        ("ellipse", json!({})),
        ("object.stroke", json!({"swatch": "[Black]", "weight": 30, "align": "inside"})),
    ]
}

fn auto_size(s: &mut Session, id: ItemId, mode: &str) {
    s.execute("object.textFrameOptions", &json!({"ids": [id.0], "autoSize": mode, "autoSizeReference": "topLeft"})).unwrap();
}

/// A frame with a shape or a stroke of its own was measured inside the shape it had, so a frame
/// too short for its text shrank to the lines it already showed (#5204).
#[test]
fn height_only_grows_a_shaped_or_stroked_frame_until_its_text_shows() {
    for style in styles() {
        for text in [LONG, MIXED] {
            let mut s = session();
            let (id, sid) = styled_frame(&mut s, text, style.clone());
            let before = bounds(&s, id);
            assert!(overset(&s, sid), "{style:?}: the fixture frame is too short");
            auto_size(&mut s, id, "heightOnly");
            let b = bounds(&s, id);
            assert!(!overset(&s, sid) && b.height() > before.height(), "{style:?}: {b:?}");
            assert!((b.y0 - before.y0).abs() < 1e-6 && (b.width() - before.width()).abs() < 1e-6, "{style:?}: {b:?}");
            // No taller than the text needs: with a little less height it no longer all shows.
            s.edit(|d, _| {
                d.item_mut(id).unwrap().text_frame_mut().unwrap().options.auto_size = AutoSize::Off;
                crate::autosize::resize(d, id, Rect::new(b.x0, b.y0, b.x1, b.y1 - 12.0));
                Ok(())
            })
            .unwrap();
            assert!(overset(&s, sid), "{style:?}: {b:?} is taller than its text");
        }
    }
}

/// Auto-size and Fit Frame to Content show the same text in a frame of about the same height.
#[test]
fn height_only_agrees_with_fit_frame_to_content_on_rounded_corners() {
    let height = |fit: bool| {
        let mut s = session();
        let (id, sid) = styled_frame(&mut s, MIXED, styles()[0].clone());
        if fit {
            s.execute("object.fit", &json!({"ids": [id.0], "mode": "fitFrameToContent", "axis": "height"})).unwrap();
        } else {
            auto_size(&mut s, id, "heightOnly");
        }
        assert!(!overset(&s, sid));
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
        (bounds(&s, id).height(), cs.line_count(), cs.frames[0].lines.iter().map(|l| l.descent).fold(0.0, f64::max))
    };
    let ((auto, auto_lines, descent), (fit, fit_lines, _)) = (height(false), height(true));
    assert_eq!(auto_lines, fit_lines);
    // Auto-size keeps the last line's descenders inside, Fit Frame to Content may end at its baseline.
    assert!(auto >= fit - 0.1 && auto <= fit + descent + 0.1, "{auto} vs {fit}");
}

#[test]
fn the_other_auto_size_modes_show_the_text_of_a_shaped_frame() {
    for style in styles() {
        for (mode, no_line_breaks) in [
            ("widthOnly", true),
            ("heightAndWidth", false),
            ("heightAndWidth", true),
            ("heightAndWidthProportionally", false),
            ("heightAndWidthProportionally", true),
        ] {
            let mut s = session();
            let (id, sid) = styled_frame(&mut s, "A headline of words", style.clone());
            s.execute("object.textFrameOptions", &json!({"ids": [id.0], "noLineBreaks": no_line_breaks})).unwrap();
            if mode == "widthOnly" {
                // Room for one line in the height this mode keeps.
                s.edit(|d, _| Ok(crate::autosize::resize(d, id, Rect::new(50.0, 50.0, 300.0, 140.0)))).unwrap();
            }
            auto_size(&mut s, id, mode);
            let (b, context) = (bounds(&s, id), format!("{mode} {no_line_breaks} {style:?}"));
            assert!(!overset(&s, sid), "{context}: {b:?}");
            assert!(b.width() < 1000.0 && b.height() < 1000.0, "{context}: {b:?} is far larger than its text");
            if no_line_breaks {
                let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
                assert_eq!(cs.line_count(), 1, "{context}: {b:?}");
            }
        }
    }
}

/// Wrap around an object under the frame is where the frame ends up, not where it was.
#[test]
fn height_only_grows_from_its_centre_past_an_object_that_wraps_its_text() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [50.0, 50.0, 200.0, 90.0], json!({"autoSizeReference": "center"}));
    s.execute("text.insert", &json!({"text": format!("{LONG} {LONG}")})).unwrap();
    let wrap = s.execute("frame.create", &json!({"rect": [50.0, 95.0, 200.0, 180.0], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.textWrap", &json!({"mode": "boundingBox", "ids": [wrap]})).unwrap();
    s.execute("object.textFrameOptions", &json!({"ids": [id.0], "autoSize": "heightOnly"})).unwrap();
    assert!(!overset(&s, sid), "{:?}", bounds(&s, id));
}

#[test]
fn height_only_leaves_room_for_the_footnotes_under_the_text() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 186.0, 56.0], json!({"autoSize": "heightOnly", "autoSizeReference": "topLeft"}));
    s.execute("text.insert", &json!({"text": LONG})).unwrap();
    let without = bounds(&s, id).height();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
    assert!(bounds(&s, id).height() > without && !overset(&s, sid), "{:?}", bounds(&s, id));
}

#[test]
fn a_rounded_frame_follows_its_text_and_undo_restores_it() {
    let mut s = session();
    let (id, sid) = styled_frame(&mut s, LONG, styles()[0].clone());
    let before = bounds(&s, id);
    auto_size(&mut s, id, "heightOnly");
    let fitted = bounds(&s, id);
    let end = LONG.len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": end, "focus": end})).unwrap();
    s.execute("text.insert", &json!({"text": format!("\n{LONG}")})).unwrap();
    assert!(bounds(&s, id).height() > fitted.height() + 20.0 && !overset(&s, sid));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(bounds(&s, id), fitted);
    clear(&mut s, sid);
    assert!(bounds(&s, id).height() < fitted.height() - 20.0);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(bounds(&s, id), before);
}
