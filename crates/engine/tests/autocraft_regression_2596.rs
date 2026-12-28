//! End reaches the end of the line the caret is on, also when the caret sits at the first letter of a wrapped line.
use designcraft_engine::Session;
use serde_json::json;

#[test]
fn line_end_from_the_start_of_a_wrapped_line_reaches_its_end() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar papa quebec romeo";
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 120, 400], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let mv = |s: &mut Session, dir: &str| s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"].as_u64().unwrap() as usize;

    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let first_end = mv(&mut s, "lineEnd");
    assert!(first_end > 0 && first_end < text.len(), "the text wraps: {first_end}");
    assert_eq!(mv(&mut s, "lineEnd"), first_end, "a second End stays at the end of the line");

    // The caret at the first letter of the second line.
    let second_start = mv(&mut s, "right");
    assert!(second_start > first_end);
    assert_eq!(mv(&mut s, "lineStart"), second_start, "Home stays at the start of its line");
    s.execute("text.select", &json!({"story": sid, "anchor": second_start, "focus": second_start})).unwrap();
    let second_end = mv(&mut s, "lineEnd");
    assert!(second_end > second_start, "End moves to the end of the second line: {second_start} -> {second_end}");
    assert_eq!(mv(&mut s, "lineEnd"), second_end, "a second End stays put");
}

#[test]
fn line_end_of_a_line_without_trailing_spaces_stays_on_the_line() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "supercalifragilisticexpialidocious".repeat(4);
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 120, 400], "content": "text", "text": text})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let mv = |s: &mut Session, dir: &str| s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"].as_u64().unwrap() as usize;

    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let first_end = mv(&mut s, "lineEnd");
    assert!(first_end > 0 && first_end < text.len(), "the word wraps: {first_end}");
    assert_eq!(mv(&mut s, "lineEnd"), first_end, "a second End stays on the line");
}
