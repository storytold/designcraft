use designcraft_doc::cjk::CharacterAlignment as A;
use designcraft_doc::framegrid::LineAlignment as L;
use designcraft_doc::{Align, FrameGrid, GridAlign, StoryId};
use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

/// A text frame with `text`, selected; extra `p` keys go to `frame.create`.
fn frame(s: &mut Session, text: &str, p: Value) -> (u64, StoryId) {
    let mut q = json!({"rect": [36, 36, 300, 300], "content": "text", "text": text, "caret": false});
    if let (Some(q), Some(p)) = (q.as_object_mut(), p.as_object()) {
        q.extend(p.clone());
    }
    let r = s.execute("frame.create", &q).unwrap();
    (r["id"].as_u64().unwrap(), StoryId(r["story"].as_u64().unwrap()))
}

fn grid(s: &Session, sid: StoryId) -> Option<FrameGrid> {
    s.doc().unwrap().doc.story(sid).unwrap().frame_grid.clone()
}

#[test]
fn frame_type_makes_a_story_a_frame_grid_and_back() {
    let mut s = session();
    let (id, sid) = frame(&mut s, "原稿", json!({}));
    assert_eq!(grid(&s, sid), None);
    s.execute("object.frameType", &json!({"type": "grid"})).unwrap();
    assert_eq!(grid(&s, sid), Some(s.doc().unwrap().doc.settings.frame_grid.sanitized()), "the document's grid");
    let info = s.execute("object.frameGridInfo", &json!({"ids": [id]})).unwrap();
    assert_eq!(info["grids"][0]["story"], json!(sid.0));
    // A story that is a frame grid keeps its grid.
    s.execute("object.frameGridOptions", &json!({"size": 10})).unwrap();
    s.execute("object.frameType", &json!({"type": "grid"})).unwrap();
    assert_eq!(grid(&s, sid).map(|g| g.size), Some(10.0));
    s.execute("object.frameType", &json!({"type": "text", "ids": [id]})).unwrap();
    assert_eq!(grid(&s, sid), None);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(grid(&s, sid).map(|g| g.size), Some(10.0), "undo brings the grid back");
    assert!(s.execute("object.frameType", &json!({"type": "sideways"})).is_err());
}

#[test]
fn every_frame_of_a_thread_follows_its_story() {
    let mut s = session();
    let (a, sid) = frame(&mut s, "原稿用紙", json!({}));
    let b = s.execute("frame.create", &json!({"rect": [320, 36, 500, 300], "content": "text", "caret": false})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
    s.execute("object.frameType", &json!({"type": "grid", "ids": [b]})).unwrap();
    assert!(grid(&s, sid).is_some());
    let info = s.execute("object.frameGridInfo", &json!({"ids": [a, b]})).unwrap();
    assert_eq!(info["grids"].as_array().unwrap().len(), 2, "{info}");
}

#[test]
fn frame_grid_options_set_the_grid_and_check_their_values() {
    let mut s = session();
    let (_, sid) = frame(&mut s, "漢字", json!({"grid": true}));
    s.execute(
        "object.frameGridOptions",
        &json!({"size": 10, "hScale": 0.9, "charAki": 1, "lineAki": 5, "font": "Source Serif 4", "lineAlignment": "centerJustify", "gridAlignment": "none", "characterAlignment": "icfBottom"}),
    )
    .unwrap();
    let g = grid(&s, sid).unwrap();
    assert_eq!((g.size, g.h_scale, g.char_aki, g.line_aki), (10.0, 0.9, 1.0, 5.0));
    assert_eq!(
        (g.font.as_deref(), g.line_alignment, g.grid_alignment, g.character_alignment),
        (Some("Source Serif 4"), L::CenterJustify, None, A::IcfBottom)
    );
    // Out of range numbers are brought in; unknown values are refused and change nothing.
    s.execute("object.frameGridOptions", &json!({"size": 1e300, "lineAki": -1e300})).unwrap();
    let g = grid(&s, sid).unwrap();
    assert_eq!(g, g.sanitized());
    assert!(s.execute("object.frameGridOptions", &json!({"lineAlignment": "sideways"})).is_err());
    assert!(s.execute("object.frameGridOptions", &json!({"size": "large"})).is_err());
    assert_eq!(grid(&s, sid), Some(g));
    // A text frame isn't a frame grid.
    let _ = frame(&mut s, "text", json!({}));
    assert!(s.execute("object.frameGridOptions", &json!({"size": 10})).is_err());
}

#[test]
fn frame_create_makes_a_frame_grid() {
    let mut s = session();
    let (_, sid) = frame(&mut s, "", json!({"grid": {"size": 9, "gridAlignment": "emTop"}}));
    let g = grid(&s, sid).unwrap();
    assert_eq!((g.size, g.grid_alignment), (9.0, Some(A::EmTop)));
    let (_, sid) = frame(&mut s, "", json!({"grid": false}));
    assert_eq!(grid(&s, sid), None);
    assert!(s.execute("frame.create", &json!({"rect": [0, 0, 10, 10], "content": "text", "grid": 3})).is_err());
}

/// A new frame grid starts in its grid's format: what is typed in it is at the grid's size and its
/// lines are on the rows, without Apply Grid Format. A frame made a frame grid later keeps its format.
#[test]
fn a_new_frame_grid_starts_in_its_grid_format() {
    let mut s = session();
    for text in ["", "漢字\n仮名"] {
        let (_, sid) = frame(&mut s, text, json!({"grid": {"size": 10, "lineAki": 8, "gridAlignment": "emTop", "lineAlignment": "centerJustify"}}));
        let doc = &s.doc().unwrap().doc;
        let st = doc.story(sid).unwrap();
        for pf in &st.paras {
            let (p, base) = doc.styles.resolve_para(pf);
            assert_eq!(
                (p.align, p.grid_align, p.grid_reference, p.cjk_grid_tracking, p.auto_leading),
                (Align::CenterJustified, GridAlign::AllLines, A::EmTop, true, 1.0),
                "{text:?}"
            );
            // The format typing takes in an empty story, and the text's own in one with text.
            assert_eq!(doc.styles.resolve_char(&base, st.char_format_at(0)).size, 10.0, "{text:?}");
        }
    }
    // The lines of text typed into an empty one are a row apart (18 pt), not a leading apart.
    let (_, sid) = frame(&mut s, "", json!({"rect": [36, 36, 156, 300], "caret": true, "grid": {"size": 12, "lineAki": 6}}));
    s.execute("text.insert", &json!({"text": "これがフレームグリッドです。皆さんが期待しているものになっているか"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let cs = designcraft_compose::compose_story(doc, sid, &designcraft_compose::ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.len() > 2, "{} lines", lines.len());
    for pair in lines.windows(2) {
        assert!((pair[1].baseline - pair[0].baseline - 18.0).abs() < 1e-6, "{} then {}", pair[0].baseline, pair[1].baseline);
    }
    // A text frame made a frame grid keeps its format (Apply Grid Format sets it).
    let (_, sid) = frame(&mut s, "漢字", json!({}));
    s.execute("object.frameType", &json!({"type": "grid"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    assert_eq!(doc.styles.resolve_para(&doc.story(sid).unwrap().paras[0]).0.grid_align, GridAlign::None);
}

#[test]
fn apply_grid_format_sets_the_text_from_its_grid() {
    let mut s = session();
    let grid_settings = json!({"size": 10, "hScale": 0.9, "vScale": 1.1, "font": "Source Serif 4", "lineAlignment": "centerJustify", "gridAlignment": "emTop", "characterAlignment": "icfBottom"});
    let (_, sid) = frame(&mut s, "漢字\n仮名", json!({ "grid": grid_settings }));
    s.execute("type.applyGridFormat", &json!({})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let st = doc.story(sid).unwrap();
    for pos in [0, st.text.len() - 1] {
        let c = doc.styles.resolve_char(&doc.styles.resolve_para(&st.paras[st.para_at(pos)]).1, st.char_format_at(pos + 1));
        assert_eq!(
            (c.size, c.h_scale, c.v_scale, c.font_family.as_str(), c.character_alignment),
            (10.0, 0.9, 1.1, "Source Serif 4", A::IcfBottom),
            "at {pos}"
        );
    }
    for pf in &st.paras {
        let (p, _) = doc.styles.resolve_para(pf);
        assert_eq!(
            (p.align, p.grid_align, p.grid_reference, p.cjk_grid_tracking, p.auto_leading),
            (Align::CenterJustified, GridAlign::AllLines, A::EmTop, true, 1.0)
        );
    }
    // A grid alignment of None leaves the lines off the grid.
    s.execute("object.frameGridOptions", &json!({"gridAlignment": "none"})).unwrap();
    s.execute("type.applyGridFormat", &json!({})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let st = doc.story(sid).unwrap();
    assert_eq!(doc.styles.resolve_para(&st.paras[0]).0.grid_align, GridAlign::None);
}

#[test]
fn apply_grid_format_takes_only_the_selected_text_and_only_in_a_frame_grid() {
    let mut s = session();
    // A text frame made a frame grid: its text is not in the grid's format yet.
    let (_, sid) = frame(&mut s, "漢字仮名", json!({}));
    s.execute("object.frameType", &json!({"type": "grid"})).unwrap();
    s.execute("object.frameGridOptions", &json!({"size": 10})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": "漢".len()})).unwrap();
    s.execute("type.applyGridFormat", &json!({})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let st = doc.story(sid).unwrap();
    let size = |pos: usize| doc.styles.resolve_char(&doc.styles.resolve_para(&st.paras[0]).1, st.char_format_at(pos + 1)).size;
    assert_eq!(size(0), 10.0);
    assert_ne!(size("漢字".len()), 10.0, "the rest keeps its size");
    let _ = frame(&mut s, "text", json!({}));
    assert!(s.execute("type.applyGridFormat", &json!({})).is_err(), "a text frame has no grid format");
}

/// The text area of frame `id` (inner space).
fn area(s: &Session, id: u64) -> designcraft_geom::Rect {
    s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().text_area()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn a_frame_becoming_a_frame_grid_fits_whole_cells_and_keeps_them() {
    let mut s = session();
    let (id, _) = frame(&mut s, "原稿", json!({"rect": [36, 36, 241, 136]}));
    let before = area(&s, id);
    s.execute("object.frameType", &json!({"type": "grid"})).unwrap();
    // The document's grid: 12 pt cells, no character aki, 6 pt line aki (rows 18 apart). What fits
    // of the text area, rounded down, as InDesign fits it.
    let g = s.doc().unwrap().doc.settings.frame_grid.sanitized();
    let (chars, lines) = g.counts(before.width(), before.height(), false);
    let (w, h) = g.extent(chars, lines, false);
    let a = area(&s, id);
    assert!(close(a.width(), w) && close(a.height(), h) && close(a.x0, before.x0) && close(a.y0, before.y0), "{a:?} from {before:?}");
    assert!(a.width() <= before.width() && a.height() <= before.height());
    // A new size or character aki keeps the characters per line and the lines (InDesign: 22
    // cells of 10 pt with a 2 pt aki take 262).
    s.execute("object.frameGridOptions", &json!({"size": 10, "charAki": 2})).unwrap();
    let a = area(&s, id);
    assert!(close(a.width(), f64::from(chars) * 12.0 - 2.0) && close(a.height(), f64::from(lines - 1) * 16.0 + 10.0), "{a:?}");
    // Back to a text frame: the frame keeps its size.
    s.execute("object.frameType", &json!({"type": "text"})).unwrap();
    assert_eq!(area(&s, id), a);
}

#[test]
fn a_vertical_frame_grid_keeps_its_top_right_corner() {
    let mut s = session();
    let (id, _) = frame(&mut s, "原稿", json!({"rect": [100, 300, 305, 400], "vertical": true, "grid": {"size": 12, "charAki": 0, "lineAki": 6}}));
    // Characters down the frame's 100 pt height (8), rows leftwards across its 205 pt width (11).
    let a = area(&s, id);
    let (w, h) = (a.width(), a.height());
    assert!(close(h, 8.0 * 12.0) && close(w, 10.0 * 18.0 + 12.0), "{a:?}");
    assert!(close(a.x1, 305.0) && close(a.y0, 300.0), "{a:?}");
    s.execute("object.frameGridOptions", &json!({"size": 10})).unwrap();
    let a = area(&s, id);
    assert!(close(a.x1, 305.0) && close(a.height(), 80.0) && close(a.width(), 10.0 * 16.0 + 10.0), "{a:?}");
}

#[test]
fn only_rectangular_frames_are_fitted() {
    let mut s = session();
    let (id, _) = frame(&mut s, "原稿", json!({"rect": [36, 36, 241, 136], "shape": "ellipse"}));
    let before = area(&s, id);
    s.execute("object.frameType", &json!({"type": "grid"})).unwrap();
    assert_eq!(area(&s, id), before);
}
