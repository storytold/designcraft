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
    // A label in a frame much taller than its text: opening keeps the size the file gives it (it
    // was fitted to the document's own fonts); the first edit fits the frame. A frame whose text
    // is overset is the exception, see `opening_idml_grows_an_auto_size_frame_whose_text_is_overset`.
    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [36.0, 36.0, 300.0, 236.0], "content": "text"})).unwrap();
    let (id, sid) = (ItemId(r["id"].as_u64().unwrap()), StoryId(r["story"].as_u64().unwrap()));
    let orig = bounds(&s, id);
    s.execute("text.insert", &json!({"text": "Brand Bible"})).unwrap();
    // Set the option without running a command, as a file written elsewhere would have it.
    s.edit(|d, _| {
        if let Some(tf) = d.item_mut(id).and_then(designcraft_doc::Item::text_frame_mut) {
            tf.options.auto_size = AutoSize::HeightOnly;
            tf.options.auto_size_ref = 1;
        }
        Ok(())
    })
    .unwrap();
    assert!(!overset(&s, sid));
    let idml = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].clone();
    s.execute("file.openIdml", &json!({"base64": idml, "name": "labels.idml"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let (fid, story) = d.stories.values().find(|st| st.text == "Brand Bible").map(|st| (st.frames[0], st.id)).unwrap();
    let b = bounds(&s, fid);
    assert!((b.height() - orig.height()).abs() < 1e-3 && (b.y0 - orig.y0).abs() < 1e-3, "{b:?}");
    // The first edit to the story fits the frame.
    s.execute("text.select", &json!({"story": story.0, "anchor": 11, "focus": 11})).unwrap();
    s.execute("text.insert", &json!({"text": "!"})).unwrap();
    let b = bounds(&s, fid);
    assert!(b.height() < orig.height() - 1.0 && (b.y0 - orig.y0).abs() < 1e-3, "{b:?}");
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

/// An IDML with three unthreaded 170 x 40 pt frames at y = 30, 130 and 230, each with its own story:
/// frame `k` has the auto-sizing `modes[k]`, its text `texts[k]`, and, when given, a minimum height.
fn autosize_idml(modes: [&str; 3], texts: [&str; 3], extra: &str) -> Vec<u8> {
    use std::io::Write;
    let stories: String = texts
        .iter()
        .enumerate()
        .map(|(k, t)| {
            format!(
                r#"<Story Self="s{k}"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{t}</Content></CharacterStyleRange></ParagraphStyleRange></Story>"#
            )
        })
        .collect();
    let frames: String = modes
        .iter()
        .enumerate()
        .map(|(k, mode)| {
            let (x, y) = (30.0, 30.0 + 100.0 * k as f64);
            let pts: String = [(x, y), (x, y + 40.0), (x + 170.0, y + 40.0), (x + 170.0, y)]
                .iter()
                .map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#))
                .collect();
            format!(
                r#"<TextFrame Self="t{k}" ParentStory="s{k}" PreviousTextFrame="n" NextTextFrame="n" ItemTransform="1 0 0 1 0 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties><TextFramePreference AutoSizingType="{mode}" AutoSizingReferencePoint="TopCenterPoint" {extra}/></TextFrame>"#
            )
        })
        .collect();
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0" Self="d">
<DocumentPreference PageWidth="260" PageHeight="400" FacingPages="false"/>
<RootCharacterStyleGroup Self="rc"><CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/></RootCharacterStyleGroup>
<RootParagraphStyleGroup Self="rp"><ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12"/></RootParagraphStyleGroup>
{stories}
<Spread Self="sp1" ItemTransform="1 0 0 1 0 0"><Page Self="p1" GeometricBounds="0 0 400 260" ItemTransform="1 0 0 1 0 0"/>{frames}</Spread>
</Document>"#
    );
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(b"application/vnd.adobe.indesign-idml-package").unwrap();
    w.start_file("designmap.xml", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(designmap.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

/// The frames of an opened IDML in file order: (inner height, y of the top, text overset).
fn opened_frames(bytes: &[u8]) -> Vec<(f64, f64, bool)> {
    let mut s = Session::new();
    s.execute("file.openIdml", &json!({"base64": crate::cmd::base64_encode(bytes), "name": "in.idml"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let mut frames: Vec<(f64, f64, bool)> = d
        .stories
        .keys()
        .map(|&sid| {
            let fid = d.story(sid).unwrap().frames[0];
            let b = d.item(fid).unwrap().bounds();
            (b.height(), b.y0, designcraft_compose::compose_story(d, sid, &Default::default()).is_overset())
        })
        .collect();
    frames.sort_by(|a, b| a.1.total_cmp(&b.1));
    frames
}

/// A frame stored shorter than its text keeps the text on open: a height-auto-size frame grows
/// downward from its top reference point (issues #3286 and #4487), while a frame whose text fits,
/// or that does not auto-size, keeps the size the file gave it.
#[test]
fn opening_idml_grows_an_auto_size_frame_whose_text_is_overset() {
    let long = LONG.repeat(3);
    let bytes = autosize_idml(["HeightOnly", "HeightOnly", "Off"], [&long, "short", &long], "");
    let f = opened_frames(&bytes);
    assert!(f[0].0 > 40.0 + 1.0 && !f[0].2, "the overset auto-size frame grows to hold its text: {f:?}");
    assert!((f[0].1 - 30.0).abs() < 1e-3, "it grows from its top: {f:?}");
    assert!((f[1].0 - 40.0).abs() < 1e-3 && !f[1].2, "a frame whose text fits keeps its height, not shrunk to the text: {f:?}");
    assert!((f[2].0 - 40.0).abs() < 1e-3 && f[2].2, "a frame without auto-size keeps its height and stays overset: {f:?}");
}

/// In a thread of two auto-size frames only the last one grows when the story is overset on open.
#[test]
fn growing_an_overset_thread_grows_only_its_last_frame() {
    let mut s = session();
    let (a, sid) = frame(&mut s, [36.0, 36.0, 186.0, 76.0], json!({"autoSize": "heightOnly"}));
    let b = s.execute("frame.create", &json!({"rect": [36.0, 200.0, 186.0, 240.0], "content": "x"})).unwrap()["id"].as_u64().unwrap();
    s.edit(|d, _| Ok(d.thread(a, ItemId(b))?)).unwrap();
    let mut d = (*s.doc().unwrap().doc).clone();
    d.item_mut(ItemId(b)).and_then(designcraft_doc::Item::text_frame_mut).unwrap().options.auto_size = AutoSize::HeightOnly;
    let text = LONG.repeat(3);
    d.set_story_text(sid, &text).unwrap();
    let (ha, hb) = (d.item(a).unwrap().inner_bounds().height(), d.item(ItemId(b)).unwrap().inner_bounds().height());
    assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    assert!(crate::autosize::grow_overset(&mut d));
    assert!((d.item(a).unwrap().inner_bounds().height() - ha).abs() < 1e-6, "the first frame keeps its height");
    assert!(d.item(ItemId(b)).unwrap().inner_bounds().height() > hb + 1.0, "the last frame grows");
}

#[test]
fn opening_idml_respects_minimum_height_and_bottom_reference_point() {
    let long = LONG.repeat(2);
    let bytes = autosize_idml(
        ["HeightOnly", "HeightOnly", "Off"],
        [&long, "short", "short"],
        r#"MinimumHeightForAutoSizing="200" UseMinimumHeightForAutoSizing="true""#,
    );
    // Replace TopCenterPoint with BottomCenterPoint on frame 0 so it grows upward from y = 70.
    let mut s = Session::new();
    s.execute("file.openIdml", &json!({"base64": crate::cmd::base64_encode(&bytes), "name": "in.idml"})).unwrap();
    let f = opened_frames(&bytes);
    assert!(f[0].0 >= 200.0 - 1e-3 && !f[0].2, "overset frame grows to at least MinimumHeightForAutoSizing: {f:?}");
    assert!((f[1].0 - 40.0).abs() < 1e-3 && !f[1].2, "fitting frame keeps its stored height even below minimum: {f:?}");

    // BottomCenterPoint: frame grows upward, keeping its bottom edge at y = 70.
    let mut s = session();
    let (id, sid) = frame(&mut s, [30.0, 30.0, 200.0, 70.0], json!({"autoSize": "heightOnly", "autoSizeReference": "bottomCenter"}));
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(sid, &long).unwrap();
    assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    assert!(crate::autosize::grow_overset(&mut d));
    let b = d.item(id).unwrap().inner_bounds();
    assert!((b.y1 - 70.0).abs() < 1e-6 && b.y0 < 30.0, "BottomCenterPoint grows upward: {b:?}");
    assert!(!designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
}

#[test]
fn opening_idml_grows_width_only_and_height_and_width_frames() {
    // WidthOnly with noLineBreaks grows wider; HeightAndWidth with noLineBreaks grows wider too.
    let mut s = session();
    let (w_id, w_sid) =
        frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let (hw_id, hw_sid) =
        frame(&mut s, [30.0, 130.0, 80.0, 170.0], json!({"autoSize": "heightAndWidth", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let mut d = (*s.doc().unwrap().doc).clone();
    let hwb_before = d.item(hw_id).unwrap().inner_bounds();
    d.set_story_text(w_sid, "A single long line that is wider than 50 points").unwrap();
    d.set_story_text(hw_sid, "Another single long line that is wider than 50 points").unwrap();
    assert!(designcraft_compose::compose_story(&d, w_sid, &Default::default()).is_overset());
    assert!(designcraft_compose::compose_story(&d, hw_sid, &Default::default()).is_overset());
    assert!(crate::autosize::grow_overset(&mut d));
    let wb = d.item(w_id).unwrap().inner_bounds();
    let hwb = d.item(hw_id).unwrap().inner_bounds();
    assert!(wb.width() > 50.0 + 10.0 && (wb.height() - 40.0).abs() < 1e-6, "WidthOnly grew horizontally: {wb:?}");
    assert!(
        hwb.width() > hwb_before.width() + 10.0 && hwb.height() >= hwb_before.height() - 1e-6,
        "HeightAndWidth grew without shrinking height: {hwb:?}"
    );
    assert!(!designcraft_compose::compose_story(&d, w_sid, &Default::default()).is_overset());
    assert!(!designcraft_compose::compose_story(&d, hw_sid, &Default::default()).is_overset());
}

#[test]
fn grow_overset_reverts_when_overset_cannot_be_cured() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [36.0, 36.0, 186.0, 76.0], json!({"autoSize": "heightOnly"}));
    let mut d = (*s.doc().unwrap().doc).clone();
    // Text taller than MAX_SIDE cannot be cured by growing a HeightOnly frame.
    d.set_story_text(sid, &LONG.repeat(250)).unwrap();
    let before = d.item(id).unwrap().inner_bounds();
    assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    assert!(!crate::autosize::grow_overset(&mut d));
    assert_eq!(d.item(id).unwrap().inner_bounds(), before, "incurable overset must not bloat frame to MAX_SIDE");
}

#[test]
fn grow_overset_grows_missing_font_frame_when_overset_and_keeps_fitting_frame() {
    let mut s = session();
    let (over_id, over_sid) = frame(&mut s, [30.0, 30.0, 150.0, 50.0], json!({"autoSize": "heightOnly"}));
    let (fit_id, fit_sid) = frame(&mut s, [30.0, 200.0, 300.0, 400.0], json!({"autoSize": "heightOnly"}));
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(over_sid, &LONG.repeat(2)).unwrap();
    d.set_story_text(fit_sid, "Short").unwrap();
    for sid in [over_sid, fit_sid] {
        for pf in &mut d.story_mut(sid).unwrap().paras {
            pf.chars.font_family = Some("MissingTestFontFamilyXYZ".into());
        }
    }
    let over_before = d.item(over_id).unwrap().inner_bounds();
    let fit_before = d.item(fit_id).unwrap().inner_bounds();
    assert!(designcraft_compose::compose_story(&d, over_sid, &Default::default()).is_overset());
    assert!(!designcraft_compose::compose_story(&d, fit_sid, &Default::default()).is_overset());
    assert!(crate::autosize::grow_overset(&mut d));
    assert!(d.item(over_id).unwrap().inner_bounds().height() > over_before.height() + 10.0, "overset missing-font frame grows");
    assert!(!designcraft_compose::compose_story(&d, over_sid, &Default::default()).is_overset());
    assert_eq!(d.item(fit_id).unwrap().inner_bounds(), fit_before, "fitting missing-font frame keeps its size");
}

#[test]
fn fitted_includes_neighbour_anchored_wrap_exclusions() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [30.0, 30.0, 180.0, 90.0], json!({"autoSize": "heightOnly"}));
    let (_n_id, n_sid) = frame(&mut s, [30.0, 30.0, 180.0, 90.0], json!({}));
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(sid, LONG).unwrap();
    // Neighbour story places a wrapping anchored object overlapping `id`'s top area.
    anchor_wrap(&mut d, n_sid, Rect::new(0.0, 0.0, 140.0, 40.0));
    assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    assert!(crate::autosize::grow_overset(&mut d));
    assert!(!designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset(), "fitted must account for neighbour wrap");
    assert!(d.item(id).unwrap().inner_bounds().height() > 60.0);
}

/// A wrapping rectangle of `rect`, anchored as the whole text of story `sid`.
fn anchor_wrap(d: &mut designcraft_doc::Document, sid: StoryId, rect: Rect) {
    anchor_wrap_at(d, sid, 0, ItemId(9998), rect);
}

/// A wrapping rectangle of `rect` with item id `id` (unique in `d`), anchored at byte `at` of
/// story `sid`.
fn anchor_wrap_at(d: &mut designcraft_doc::Document, sid: StoryId, at: usize, id: ItemId, rect: Rect) {
    let mut item =
        designcraft_doc::Item::new(id, designcraft_doc::LayerId(0), designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(rect));
    item.wrap = designcraft_doc::TextWrap { mode: designcraft_doc::WrapMode::BoundingBox, ..Default::default() };
    d.story_mut(sid).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(item, designcraft_doc::AnchorPosition::default()));
}

/// The stored frame doesn't reach the wrapping page item below it, the grown one does: the frame
/// is measured again with that wrap, not given back its stored size as incurably overset.
#[test]
fn grow_overset_measures_again_when_the_grown_frame_meets_page_item_wrap() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [30.0, 30.0, 180.0, 70.0], json!({"autoSize": "heightOnly", "autoSizeReference": "topLeft"}));
    let w = s.execute("frame.create", &json!({"rect": [0.0, 90.0, 220.0, 140.0], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("object.textWrap", &json!({"ids": [w], "mode": "boundingBox"})).unwrap();
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(sid, &LONG.repeat(2)).unwrap();
    assert!(crate::autosize::grow_overset(&mut d));
    assert!(!designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    assert!(d.item(id).unwrap().inner_bounds().y1 > 140.0, "{:?}", d.item(id).unwrap().inner_bounds());
}

/// Growing a frame with text wrap must not push a neighbouring story that fitted into overset.
#[test]
fn grow_overset_keeps_the_frame_when_its_wrap_would_overset_a_neighbour() {
    let mut s = session();
    let (a, a_sid) = frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let (b, b_sid) = frame(&mut s, [100.0, 30.0, 180.0, 50.0], json!({}));
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(a_sid, "A single long line that is wider than 50 points").unwrap();
    d.set_story_text(b_sid, "Short").unwrap();
    d.item_mut(a).unwrap().wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    let overset = |d: &designcraft_doc::Document, sid| designcraft_compose::compose_story(d, sid, &Default::default()).is_overset();
    assert!(overset(&d, a_sid) && !overset(&d, b_sid));
    let (before_a, before_b) = (d.item(a).unwrap().inner_bounds(), d.item(b).unwrap().inner_bounds());
    assert!(!crate::autosize::grow_overset(&mut d));
    assert!(!overset(&d, b_sid), "the neighbour still fits");
    assert_eq!((d.item(a).unwrap().inner_bounds(), d.item(b).unwrap().inner_bounds()), (before_a, before_b));
}

/// A neighbour's wrapping object further right than the text needs doesn't widen the frame, and
/// one in the way widens it only as far as the text needs.
#[test]
fn width_fitting_does_not_count_the_room_right_of_a_wrap() {
    let width = |wrap_x: f64| {
        let mut s = session();
        let (id, sid) =
            frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
        let (_, n_sid) = frame(&mut s, [30.0 + wrap_x, 30.0, 130.0 + wrap_x, 130.0], json!({}));
        let mut d = (*s.doc().unwrap().doc).clone();
        d.set_story_text(sid, "A single long line wider than the frame").unwrap();
        anchor_wrap(&mut d, n_sid, Rect::new(0.0, 0.0, 40.0, 40.0));
        assert!(crate::autosize::grow_overset(&mut d), "wrap at {wrap_x}");
        assert!(!designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
        d.item(id).unwrap().inner_bounds().width()
    };
    let far = width(400.0);
    assert!(far < 300.0, "{far}");
    let near = width(100.0);
    assert!(near > far + 20.0 && near < far + 100.0, "{near} vs {far}");
}

/// Wrap over the left of a width-only frame pushes a short line down at narrow widths. The frame
/// grows until the line sits beside the wrap: its height can't take the line below it.
#[test]
fn width_fitting_widens_past_a_wrap_over_the_left_of_the_frame() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let w = s.execute("frame.create", &json!({"rect": [0.0, 0.0, 90.0, 130.0], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("object.textWrap", &json!({"ids": [w], "mode": "boundingBox"})).unwrap();
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(sid, "Hi").unwrap();
    assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    assert!(crate::autosize::grow_overset(&mut d));
    assert!(!designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
    let b = d.item(id).unwrap().inner_bounds();
    assert!(b.x1 > 90.0 && b.x1 < 130.0 && (b.height() - 40.0).abs() < 1e-3, "{b:?}");
}

/// The part of a stroke inside the frame takes room from the text, so the fitted frame pads for it.
#[test]
fn grow_overset_leaves_room_for_the_stroke() {
    let mut s = session();
    let (id, sid) = frame(&mut s, [30.0, 30.0, 180.0, 70.0], json!({"autoSize": "heightOnly", "autoSizeReference": "topLeft"}));
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(sid, &LONG.repeat(2)).unwrap();
    d.item_mut(id).unwrap().stroke = designcraft_doc::Stroke { swatch: "[Black]".into(), weight: 20.0, ..Default::default() };
    assert!(d.item(id).unwrap().stroke_inside() > 0.0);
    assert!(crate::autosize::grow_overset(&mut d));
    assert!(!designcraft_compose::compose_story(&d, sid, &Default::default()).is_overset());
}

/// A neighbour that was already overset must not lose more of its visible text either.
#[test]
fn grow_overset_keeps_the_frame_when_its_wrap_would_hide_more_of_an_overset_neighbour() {
    let mut s = session();
    let (a, a_sid) = frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let (_, b_sid) = frame(&mut s, [100.0, 30.0, 180.0, 50.0], json!({}));
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(a_sid, "A single long line that is wider than 50 points").unwrap();
    d.set_story_text(b_sid, LONG).unwrap();
    d.item_mut(a).unwrap().wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    let visible = |d: &designcraft_doc::Document| designcraft_compose::compose_story(d, b_sid, &Default::default()).overset_at;
    let shown = visible(&d);
    assert!(shown.is_some_and(|n| n > 0), "the neighbour shows part of its text: {shown:?}");
    let before = d.item(a).unwrap().inner_bounds();
    assert!(!crate::autosize::grow_overset(&mut d));
    assert_eq!(visible(&d), shown);
    assert_eq!(d.item(a).unwrap().inner_bounds(), before);
}

/// An overset neighbour can lose table rows without its overset byte moving: that stays at the
/// table's paragraph.
#[test]
fn grow_overset_keeps_the_frame_when_its_wrap_would_hide_table_rows_of_a_neighbour() {
    // The neighbour under the frame's wrap loses rows; one out of its reach keeps them.
    for (x, grows) in [(100.0, false), (400.0, true)] {
        let mut s = session();
        let (a, a_sid) =
            frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
        let (_, b_sid) = frame(&mut s, [x, 30.0, x + 80.0, 160.0], json!({}));
        s.execute("text.insert", &json!({"text": "Intro\n"})).unwrap();
        s.execute("table.insert", &json!({"rows": 30, "cols": 1})).unwrap();
        let mut d = (*s.doc().unwrap().doc).clone();
        d.set_story_text(a_sid, "A single long line that is wider than 50 points").unwrap();
        d.item_mut(a).unwrap().wrap.mode = designcraft_doc::WrapMode::BoundingBox;
        let shown = |d: &designcraft_doc::Document| {
            let cs = designcraft_compose::compose_story(d, b_sid, &Default::default());
            (cs.overset_at, cs.frames.iter().flat_map(|f| &f.tables).map(|t| t.rows.len()).sum::<usize>())
        };
        let before = shown(&d);
        assert!(before.0.is_some() && before.1 > 0, "the neighbour's table is split by overset: {before:?}");
        assert_eq!(crate::autosize::grow_overset(&mut d), grows, "neighbour at {x}");
        assert_eq!(shown(&d), before, "neighbour at {x}");
    }
}

/// A neighbour that the frame's wrap reflows without hiding any of its text doesn't stop the growth.
#[test]
fn grow_overset_grows_when_a_reflowed_neighbour_loses_nothing() {
    let mut s = session();
    let (a, a_sid) = frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let (_, b_sid) = frame(&mut s, [100.0, 30.0, 180.0, 400.0], json!({}));
    s.execute("text.insert", &json!({"text": "Intro\n"})).unwrap();
    s.execute("table.insert", &json!({"rows": 3, "cols": 1})).unwrap();
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(a_sid, "A single long line that is wider than 50 points").unwrap();
    d.item_mut(a).unwrap().wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    // The neighbour's overset byte, table rows and table top.
    let shown = |d: &designcraft_doc::Document| {
        let cs = designcraft_compose::compose_story(d, b_sid, &Default::default());
        let tables: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).collect();
        (cs.overset_at, tables.iter().map(|t| t.rows.len()).sum::<usize>(), tables.first().map(|t| t.rect.y0))
    };
    let before = shown(&d);
    assert!(before.0.is_none() && before.1 == 3, "the neighbour fits: {before:?}");
    assert!(crate::autosize::grow_overset(&mut d));
    let after = shown(&d);
    assert_eq!((after.0, after.1), (before.0, before.1));
    assert!(after.2 > before.2, "the wrap pushed the neighbour's table down: {before:?} {after:?}");
}

/// The frame's wrap can reflow a neighbour that moves its anchored wrap object on a later spread,
/// onto a story that has no frame on the grown frame's spread.
#[test]
fn grow_overset_keeps_the_frame_when_a_moved_anchor_would_hide_text_on_another_spread() {
    // The story under the moved object loses its text; one out of its reach keeps it.
    for (x, grows) in [(100.0, false), (400.0, true)] {
        moved_anchor_case(x, grows);
    }
}

/// The later spread's other story starts at `x`; the frame grows if `grows`.
fn moved_anchor_case(x: f64, grows: bool) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let (a, a_sid) = frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let (b, _) = frame(&mut s, [100.0, 30.0, 180.0, 90.0], json!({}));
    let next = s.execute("frame.create", &json!({"spread": 1, "rect": [100.0, 30.0, 180.0, 400.0], "content": "text"})).unwrap()["id"].clone();
    let threaded = s.execute("text.thread", &json!({"from": b.0, "to": next})).unwrap();
    let b_sid = StoryId(threaded["story"].as_u64().unwrap());
    let c = s.execute("frame.create", &json!({"spread": 1, "rect": [x, 122.0, x + 80.0, 142.0], "content": "text"})).unwrap();
    let c_sid = StoryId(c["story"].as_u64().unwrap());
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(a_sid, "A single long line that is wider than 50 points").unwrap();
    d.set_story_text(b_sid, &"b\n".repeat(8)).unwrap();
    d.set_story_text(c_sid, "c").unwrap();
    anchor_wrap_at(&mut d, b_sid, 16, ItemId(9998), Rect::new(0.0, 0.0, 80.0, 14.0));
    d.item_mut(a).unwrap().wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    let overset = |d: &designcraft_doc::Document, sid| designcraft_compose::compose_story(d, sid, &Default::default()).is_overset();
    assert!(overset(&d, a_sid) && !overset(&d, b_sid) && !overset(&d, c_sid));
    let before = d.item(a).unwrap().inner_bounds();
    let grew = crate::autosize::grow_overset(&mut d);
    assert!(!overset(&d, c_sid), "the story on the other spread still fits: {x}");
    assert_eq!(grew, grows, "story at {x}");
    assert_eq!(d.item(a).unwrap().inner_bounds() == before, !grows, "story at {x}");
}

/// A wrapping story threaded across many spreads next to the growing frame, whose growth moves none
/// of its anchored objects: only the stories on the frame's spread are compared.
#[test]
fn grow_overset_compares_only_the_frames_spread_when_no_anchor_moves() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
    let (a, a_sid) = frame(&mut s, [30.0, 30.0, 80.0, 70.0], json!({"autoSize": "widthOnly", "autoSizeReference": "topLeft", "noLineBreaks": true}));
    let (mut last, _) = frame(&mut s, [400.0, 30.0, 480.0, 90.0], json!({}));
    let mut b_sid = None;
    for spread in 1..6 {
        let next =
            s.execute("frame.create", &json!({"spread": spread, "rect": [400.0, 30.0, 480.0, 90.0], "content": "text"})).unwrap()["id"].clone();
        let threaded = s.execute("text.thread", &json!({"from": last.0, "to": next})).unwrap();
        b_sid = threaded["story"].as_u64().map(StoryId);
        last = ItemId(next.as_u64().unwrap());
    }
    let b_sid = b_sid.unwrap();
    let c = s.execute("frame.create", &json!({"spread": 3, "rect": [100.0, 30.0, 180.0, 90.0], "content": "text"})).unwrap();
    let c_sid = StoryId(c["story"].as_u64().unwrap());
    let mut d = (*s.doc().unwrap().doc).clone();
    d.set_story_text(a_sid, "A single long line that is wider than 50 points").unwrap();
    d.set_story_text(b_sid, &"b\n".repeat(20)).unwrap();
    d.set_story_text(c_sid, "c").unwrap();
    anchor_wrap_at(&mut d, b_sid, 0, ItemId(9998), Rect::new(0.0, 0.0, 40.0, 14.0));
    d.item_mut(a).unwrap().wrap.mode = designcraft_doc::WrapMode::BoundingBox;
    let before = d.clone();
    assert!(crate::autosize::grow_overset(&mut d));
    assert_eq!(crate::autosize::affected_stories(&before, &d, a, a_sid), vec![b_sid]);
}
