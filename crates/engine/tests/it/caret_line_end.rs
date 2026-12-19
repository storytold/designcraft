//! End on a wrapped line puts the caret after its last character and keeps it on that line.
use designcraft_engine::Session;
use serde_json::json;

#[test]
fn line_end_of_a_line_without_trailing_spaces_ends_after_its_last_character() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "supercalifragilisticexpialidocious".repeat(4);
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 120, 400], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let mv = |s: &mut Session, dir: &str| s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"].as_u64().unwrap() as usize;
    let select = |s: &mut Session, a: usize, f: usize| s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": f})).unwrap();

    select(&mut s, 0, 0);
    let first_end = mv(&mut s, "lineEnd");
    assert!(first_end > 0 && first_end < text.len(), "the word wraps: {first_end}");
    assert_eq!(mv(&mut s, "lineEnd"), first_end, "a second End stays on the line");
    assert_eq!(mv(&mut s, "lineStart"), 0, "Home returns to the start of the line End was pressed on");

    // The position End chose is the first byte of the next line: after the last character of the first.
    select(&mut s, first_end, first_end);
    assert_eq!(mv(&mut s, "lineStart"), first_end, "a caret placed there is on the next line");

    // Shift+End takes in the whole line.
    select(&mut s, 0, 0);
    let r = s.execute("text.move", &json!({"dir": "lineEnd", "extend": true})).unwrap();
    assert_eq!(r["pos"].as_u64().unwrap() as usize, first_end);
    assert_eq!(mv(&mut s, "lineEnd"), first_end, "a second Shift+End stays");
}

#[test]
fn a_line_end_caret_is_forgotten_once_anything_else_happens() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "supercalifragilisticexpialidocious".repeat(4);
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 120, 400], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let mv = |s: &mut Session, dir: &str| s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"].as_u64().unwrap() as usize;

    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let first_end = mv(&mut s, "lineEnd");
    // Selecting that same position again puts the caret on the next line, where it is drawn.
    s.execute("text.select", &json!({"story": sid, "anchor": first_end, "focus": first_end})).unwrap();
    assert_eq!(mv(&mut s, "lineStart"), first_end);
}

#[test]
fn up_and_the_drawn_caret_stay_on_the_line_end_was_pressed_on() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "supercalifragilisticexpialidocious".repeat(4);
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 120, 400], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let mv = |s: &mut Session, dir: &str| s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"].as_u64().unwrap() as usize;

    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let first_end = mv(&mut s, "lineEnd");
    let sel = s.doc().unwrap().selection.text.unwrap();
    assert!(s.line_end_held(sel));
    // The caret is drawn on the first line, which has no line above it: Up stays, and the caret is
    // on the first line's row, not the next one's.
    let drawn = |s: &Session, held: bool| {
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, designcraft_doc::StoryId(sid), None);
        designcraft_compose::caret_held(&cs, first_end, held).unwrap().2
    };
    assert!(drawn(&s, true) < drawn(&s, false), "held, the caret is on the line above");
    assert_eq!(mv(&mut s, "up"), first_end, "Up from the end of the first line has no line above");
    assert!(!s.line_end_held(sel));
}

#[test]
fn end_on_a_line_indented_by_spaces_after_a_forced_line_break_goes_to_its_end() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "First line of text\u{2028}    indented second line\nNext paragraph";
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 500], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let mv = |s: &mut Session, dir: &str| s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"].as_u64().unwrap() as usize;
    let after_break = text.find('\u{2028}').unwrap() + '\u{2028}'.len_utf8();
    let line_end = text.find('\n').unwrap();

    // From the start of the indented line, and from inside its indent, End goes to its end and Home
    // back to its start.
    for at in after_break..after_break + 3 {
        s.execute("text.select", &json!({"story": sid, "anchor": at, "focus": at})).unwrap();
        assert_eq!(mv(&mut s, "lineEnd"), line_end, "End from {at}");
        assert_eq!(mv(&mut s, "lineStart"), after_break, "Home from the end of the indented line");
    }
}
