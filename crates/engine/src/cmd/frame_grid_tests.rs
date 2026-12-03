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

/// A new frame grid that names no font takes a CJK font by the interface's language (or the one
/// asked for) when one is available, and the text starts in it; a grid that names its font keeps
/// it, and without a language the grid stays as the document's.
#[test]
fn a_new_frame_grid_takes_a_cjk_font_by_language() {
    let mut s = session();
    let font = |s: &Session, sid| grid(s, sid).unwrap().font;
    let (_, sid) = frame(&mut s, "", json!({"grid": true}));
    assert_eq!(font(&s, sid), None, "no interface, no language");
    let available = designcraft_fonts::FontDb::global().scoped(s.doc().unwrap().doc.font_scope).cjk_text_family("ja");
    for by_interface in [false, true] {
        s.interface_language = if by_interface { "ja".into() } else { String::new() };
        let (_, sid) = frame(&mut s, "", if by_interface { json!({"grid": true}) } else { json!({"grid": true, "gridLanguage": "ja"}) });
        assert_eq!(font(&s, sid), available, "the first available Japanese face, or none on a machine without one");
        if let Some(family) = &available {
            let doc = &s.doc().unwrap().doc;
            let st = doc.story(sid).unwrap();
            let (_, base) = doc.styles.resolve_para(&st.paras[0]);
            assert_eq!(&doc.styles.resolve_char(&base, st.char_format_at(0)).font_family, family, "typing starts in it");
        }
    }
    let (_, sid) = frame(&mut s, "", json!({"grid": {"font": "Source Serif 4"}}));
    assert_eq!(font(&s, sid).as_deref(), Some("Source Serif 4"), "a grid that names its font keeps it");
}

/// A new frame grid's paragraphs start with the kinsoku and mojikumi sets of the language it is
/// made for, so its punctuation closes up from the first character. A paragraph style that names
/// its own sets keeps them, and a text frame takes none.
#[test]
fn a_new_frame_grid_takes_its_languages_kinsoku_and_mojikumi_sets() {
    let mut s = session();
    let sets = |s: &Session, sid: StoryId| {
        let doc = &s.doc().unwrap().doc;
        let (p, _) = doc.styles.resolve_para(&doc.story(sid).unwrap().paras[0]);
        (p.kinsoku.map(|k| k.name), p.mojikumi)
    };
    let (_, sid) = frame(&mut s, "", json!({"grid": true}));
    assert_eq!(sets(&s, sid), (None, String::new()), "no interface, no language");
    let mut seen = Vec::new();
    for language in ["ja", "zh-Hans", "zh-Hant", "ko", "de"] {
        let (_, sid) = frame(&mut s, "漢字\n仮名", json!({"grid": true, "gridLanguage": language}));
        let (kinsoku, mojikumi) = sets(&s, sid);
        assert!(kinsoku.is_some(), "{language}: a kinsoku set, so punctuation can hang");
        assert_eq!(mojikumi.is_empty(), language == "ko", "{language}: Korean has no mojikumi set");
        let doc = &s.doc().unwrap().doc;
        assert!(doc.story(sid).unwrap().paras.iter().all(|pf| doc.styles.resolve_para(pf).0.mojikumi == mojikumi), "{language}: every paragraph");
        seen.push((kinsoku, mojikumi));
    }
    assert_eq!(seen[0], seen[4], "a language that is not CJK starts as Japanese, as the font does");
    assert!(seen[..4].iter().enumerate().all(|(i, a)| seen[..i].iter().all(|b| a != b)), "each language its own: {seen:?}");
    // The interface's language is the default.
    s.interface_language = "ja".into();
    let (_, sid) = frame(&mut s, "", json!({"grid": true}));
    assert_eq!(sets(&s, sid), seen[0]);
    let (_, sid) = frame(&mut s, "", json!({}));
    assert_eq!(sets(&s, sid), (None, String::new()), "a text frame keeps the document's composition");

    // A default paragraph style with its own sets keeps them.
    let name = s.doc().unwrap().doc.styles.default_paragraph.clone();
    s.execute("style.paragraph.edit", &json!({"name": name, "para": {"mojikumi": "LineEndAllOneEmEnum"}})).unwrap();
    let (_, sid) = frame(&mut s, "", json!({"grid": true}));
    assert_eq!(sets(&s, sid).1, "LineEndAllOneEmEnum");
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
fn a_resized_frame_grid_takes_the_nearest_whole_cells() {
    let mut s = session();
    // 12 pt cells, rows 18 apart: 10 cells and 6 rows (120 × 102).
    let (id, _) = frame(&mut s, "原稿", json!({"rect": [100, 100, 220, 202], "grid": {"size": 12, "charAki": 0, "lineAki": 6}}));
    let resize = |s: &mut Session, from: [f64; 4], to: [f64; 4]| {
        s.execute("transform.resize", &json!({"ids": [id], "from": from, "to": to})).unwrap();
        area(s, id)
    };
    // The right and bottom sides dragged out by less than half a cell: nothing changes; by more,
    // the frame grows a cell and a row, and its top-left corner stays.
    let a = resize(&mut s, [100.0, 100.0, 220.0, 202.0], [100.0, 100.0, 225.0, 210.0]);
    assert!(close(a.width(), 120.0) && close(a.height(), 102.0), "{a:?}");
    let a = resize(&mut s, [100.0, 100.0, 220.0, 202.0], [100.0, 100.0, 227.0, 212.0]);
    assert!(close(a.width(), 132.0) && close(a.height(), 120.0) && close(a.x0, 100.0) && close(a.y0, 100.0), "{a:?}");
    // The left side dragged in: whole cells go, and the right side stays.
    let a = resize(&mut s, [100.0, 100.0, 232.0, 220.0], [131.0, 100.0, 232.0, 220.0]);
    assert!(close(a.width(), 96.0) && close(a.x1, 232.0) && close(a.height(), 120.0), "{a:?}");
    // Never less than one cell.
    let a = resize(&mut s, [136.0, 100.0, 232.0, 220.0], [231.0, 100.0, 232.0, 101.0]);
    assert!(close(a.width(), 12.0) && close(a.height(), 12.0) && close(a.x1, 232.0), "{a:?}");
    // The Transform panel's width and height, about its reference point (here the bottom right).
    s.execute("transform.set", &json!({"ids": [id], "width": 50, "height": 50, "ref": 8})).unwrap();
    let a = area(&s, id);
    assert!(close(a.width(), 48.0) && close(a.height(), 48.0) && close(a.x1, 232.0) && close(a.y1, 112.0), "{a:?}");
    // A move leaves the size alone, and a text frame resizes freely.
    s.execute("transform.set", &json!({"ids": [id], "x": 33.3, "ref": 0})).unwrap();
    assert!(close(area(&s, id).width(), 48.0));
    s.execute("object.frameType", &json!({"type": "text", "ids": [id]})).unwrap();
    s.execute("transform.set", &json!({"ids": [id], "width": 50, "ref": 0})).unwrap();
    assert!(close(area(&s, id).width(), 50.0));
}

#[test]
fn a_resized_vertical_frame_grid_counts_its_cells_down_the_frame() {
    let mut s = session();
    let (id, _) = frame(&mut s, "原稿", json!({"rect": [100, 300, 292, 396], "vertical": true, "grid": {"size": 12, "charAki": 0, "lineAki": 6}}));
    let a = area(&s, id);
    assert!(close(a.width(), 192.0) && close(a.height(), 96.0), "{a:?}");
    // The left side dragged out by 20 (one more row of 18) and the bottom by 11 (one more cell).
    s.execute("transform.resize", &json!({"ids": [id], "from": [100, 300, 292, 396], "to": [80, 300, 292, 407]})).unwrap();
    let a = area(&s, id);
    assert!(close(a.width(), 210.0) && close(a.height(), 108.0) && close(a.x1, 292.0) && close(a.y0, 300.0), "{a:?}");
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

/// Text in the grid's format follows a change of the grid; text set otherwise keeps its own.
#[test]
fn text_in_the_grid_format_follows_the_grid() {
    let mut s = session();
    let (_, sid) = frame(&mut s, "見出し\n本文", json!({"grid": {"size": 10}}));
    // The first paragraph is set by hand: 18 pt and centred.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": "見出し".len()})).unwrap();
    s.execute("type.char", &json!({"size": 18})).unwrap();
    s.execute("type.para", &json!({"align": "center"})).unwrap();
    s.execute("selection.set", &json!({"ids": [s.doc().unwrap().doc.story(sid).unwrap().frames[0].0]})).unwrap();
    s.execute("object.frameGridOptions", &json!({"size": 12, "lineAlignment": "rightOrBottomAlign", "gridAlignment": "emTop"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let st = doc.story(sid).unwrap();
    let size = |pos: usize| doc.styles.resolve_char(&doc.styles.resolve_para(&st.paras[st.para_at(pos)]).1, st.char_format_at(pos + 1)).size;
    let para = |k: usize| doc.styles.resolve_para(&st.paras[k]).0;
    assert_eq!((size(0), size(st.text.len() - 1)), (18.0, 12.0), "the body follows, the heading keeps its size");
    assert_eq!((para(0).align, para(1).align), (Align::Center, Align::Right));
    assert_eq!((para(0).grid_reference, para(1).grid_reference), (A::EmTop, A::EmTop), "both were on the grid's alignment");
    // What is typed into an empty frame grid follows too.
    let (_, sid) = frame(&mut s, "", json!({"grid": {"size": 10}}));
    s.execute("object.frameGridOptions", &json!({"size": 14})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let st = doc.story(sid).unwrap();
    assert_eq!(doc.styles.resolve_char(&doc.styles.resolve_para(&st.paras[0]).1, st.char_format_at(0)).size, 14.0);
}

/// `chars` and `lines` size a frame in whole cells, and the info reports them with the pitches.
#[test]
fn a_frame_grid_takes_its_characters_per_line_and_lines() {
    let mut s = session();
    let (id, _) = frame(&mut s, "", json!({"grid": {"size": 10, "charAki": 2, "lineAki": 6}}));
    let info = |s: &mut Session| s.execute("object.frameGridInfo", &json!({})).unwrap()["grids"][0].clone();
    s.execute("object.frameGridOptions", &json!({"chars": 20, "lines": 5})).unwrap();
    let i = info(&mut s);
    assert_eq!((i["chars"].as_u64(), i["lines"].as_u64(), i["columns"].as_u64()), (Some(20), Some(5), Some(1)));
    assert_eq!((i["charPitch"].as_f64(), i["linePitch"].as_f64()), (Some(12.0), Some(16.0)));
    // 20 cells of 10 with 19 aki of 2, and 5 rows of 10 with 4 aki of 6.
    assert_eq!(i["size"], json!([238.0, 74.0]));
    let top_left = |s: &Session| {
        let b = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().inner_bounds();
        (b.x0, b.y0)
    };
    assert_eq!(top_left(&s), (36.0, 36.0), "a horizontal frame keeps its top-left corner");
    // One of the two alone keeps the other.
    s.execute("object.frameGridOptions", &json!({"lines": 8})).unwrap();
    let i = info(&mut s);
    assert_eq!((i["chars"].as_u64(), i["lines"].as_u64()), (Some(20), Some(8)));
    // Two columns with a gutter keep 20 characters in each column.
    s.execute("object.frameGridOptions", &json!({"columns": 2, "gutter": 10})).unwrap();
    let i = info(&mut s);
    assert_eq!((i["chars"].as_u64(), i["columns"].as_u64(), i["gutter"].as_f64()), (Some(20), Some(2), Some(10.0)));
    assert_eq!(i["size"][0], json!(2.0 * 238.0 + 10.0));
    for bad in [json!({"chars": 0}), json!({"lines": 2.5}), json!({"chars": "many"}), json!({"columns": 41}), json!({"gutter": -1})] {
        assert!(s.execute("object.frameGridOptions", &bad).is_err(), "{bad}");
    }
}
