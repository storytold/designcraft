//! The Next Style of a paragraph style: typing a Return, and Apply Style, then Next Style.

use designcraft_doc::{BASIC_PARAGRAPH, CharAttrs, CharFormat, ParaAttrs, Story, StoryId};
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A text frame with `text` and the styles Head (its Next Style is Body), Body (Next Style: itself) and Note (none).
fn setup(text: &str) -> (Session, Value) {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    run(&mut s, "style.paragraph.create", json!({"name": "Body", "chars": {"size": 10}}));
    run(&mut s, "style.paragraph.edit", json!({"name": "Body", "nextStyle": "Body"}));
    run(&mut s, "style.paragraph.create", json!({"name": "Head", "nextStyle": "Body", "chars": {"size": 30}}));
    run(&mut s, "style.paragraph.create", json!({"name": "Note"}));
    let story = run(&mut s, "frame.create", json!({"rect": [36, 36, 400, 600], "content": "text", "text": text}))["story"].clone();
    (s, story)
}

fn select(s: &mut Session, story: &Value, anchor: usize, focus: usize) {
    run(s, "text.select", json!({"story": story, "anchor": anchor, "focus": focus}));
}

fn story<'a>(s: &'a Session, id: &Value) -> &'a Story {
    s.doc().unwrap().doc.story(StoryId(id.as_u64().unwrap())).unwrap()
}

fn styles(st: &Story) -> Vec<&str> {
    st.paras.iter().map(|p| p.style.as_str()).collect()
}

fn type_keys(s: &mut Session, keys: &[&str]) {
    for k in keys {
        run(s, "text.insert", json!({"text": k}));
    }
}

#[test]
fn a_return_at_the_end_of_a_paragraph_starts_the_next_style() {
    let (mut s, id) = setup("Title");
    select(&mut s, &id, 0, 5);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    select(&mut s, &id, 5, 5);
    type_keys(&mut s, &["\n", "a", "\n", "b"]);
    assert_eq!(story(&s, &id).text, "Title\na\nb");
    assert_eq!(styles(story(&s, &id)), ["Head", "Body", "Body"]);

    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(styles(story(&s, &id)), ["Head", "Body"], "the Return and its style are one undo step");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(styles(story(&s, &id)), ["Head"]);
}

#[test]
fn a_return_elsewhere_or_without_a_next_style_keeps_the_style() {
    // (style, caret, what is typed, styles after)
    for (style, at, p, want) in [
        ("Head", 2, json!({"text": "\n"}), ["Head", "Head"]),
        ("Head", 0, json!({"text": "\n"}), ["Head", "Head"]),
        ("Head", 5, json!({"text": "\n", "raw": true}), ["Head", "Head"]),
        ("Head", 5, json!({"text": "\nmore"}), ["Head", "Head"]),
        ("Body", 5, json!({"text": "\n"}), ["Body", "Body"]),
        ("Note", 5, json!({"text": "\n"}), ["Note", "Note"]),
    ] {
        let (mut s, id) = setup("Title");
        select(&mut s, &id, 0, 5);
        run(&mut s, "style.paragraph.apply", json!({"name": style}));
        select(&mut s, &id, at, at);
        run(&mut s, "text.insert", p.clone());
        assert_eq!(styles(story(&s, &id)), want, "{style} at {at}: {p}");
    }
}

#[test]
fn the_new_paragraph_leaves_the_overrides_behind() {
    // At the end of the story, and before another paragraph.
    for text in ["Title", "Title\nNext"] {
        let (mut s, id) = setup(text);
        select(&mut s, &id, 0, 5);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "style.character.create", json!({"name": "Emphasis", "chars": {"underline": true}}));
        run(&mut s, "style.character.apply", json!({"name": "Emphasis"}));
        run(&mut s, "type.char", json!({"size": 40}));
        run(&mut s, "type.para", json!({"spaceAfter": 9}));
        select(&mut s, &id, 5, 5);
        type_keys(&mut s, &["\n"]);
        let shown = run(&mut s, "type.selectionAttrs", json!({}));
        assert_eq!((&shown["paragraphStyle"], &shown["chars"]["size"]), (&json!("Body"), &json!(10.0)), "{text}");
        type_keys(&mut s, &["a"]);
        let st = story(&s, &id);
        assert_eq!(st.paras[0].style, "Head");
        assert_ne!(st.paras[0].para, ParaAttrs::default());
        assert_eq!((st.paras[1].style.as_str(), &st.paras[1].para), ("Body", &ParaAttrs::default()), "{text}");
        assert_eq!(*st.format_after(6), CharFormat::default(), "{text}");
        assert_ne!(st.format_after(0).over, CharAttrs::default(), "the title keeps its own");
        if let Some(last) = st.paras.get(2) {
            assert_eq!(last.style, BASIC_PARAGRAPH);
        }
    }
}

#[test]
fn a_return_over_a_selection_and_in_a_table_cell_follows_too() {
    let (mut s, id) = setup("Title and more");
    select(&mut s, &id, 0, 14);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    select(&mut s, &id, 5, 14);
    type_keys(&mut s, &["\n"]);
    assert_eq!((story(&s, &id).text.as_str(), styles(story(&s, &id))), ("Title\n", vec!["Head", "Body"]));

    let (mut s, id) = setup("");
    select(&mut s, &id, 0, 0);
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    type_keys(&mut s, &["x"]);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    type_keys(&mut s, &["\n", "y"]);
    let cell = &story(&s, &id).tables.values().next().unwrap().cell(0, 0).unwrap().text;
    assert_eq!((cell.text.as_str(), styles(cell)), ("x\ny", vec!["Head", "Body"]));
}

#[test]
fn a_tracked_return_follows_and_stays_tracked() {
    let (mut s, id) = setup("Title");
    select(&mut s, &id, 0, 5);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    run(&mut s, "changes.track", json!({"on": true}));
    select(&mut s, &id, 5, 5);
    type_keys(&mut s, &["\n", "a"]);
    let st = story(&s, &id);
    assert_eq!(styles(st), ["Head", "Body"]);
    for at in [5, 6] {
        assert_eq!(st.format_after(at).over.change, Some(designcraft_doc::ChangeMark::Inserted), "byte {at}");
    }
}

/// Deleted text that is still there, marked, doesn't show, so the caret before it is at the end of the paragraph.
#[test]
fn a_return_before_tracked_deletions_follows() {
    for (text, want) in [("Title more", vec!["Head", "Body"]), ("Title more\nNext", vec!["Head", "Body", BASIC_PARAGRAPH])] {
        let (mut s, id) = setup(text);
        select(&mut s, &id, 0, 10);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "changes.track", json!({"on": true}));
        select(&mut s, &id, 5, 10);
        run(&mut s, "text.delete", json!({}));
        type_keys(&mut s, &["\n", "a"]);
        let st = story(&s, &id);
        assert!(st.text.starts_with("Title\na more"), "{:?}", st.text);
        assert_eq!(styles(st), want);
        assert_eq!(st.format_after(8).over.change, Some(designcraft_doc::ChangeMark::Deleted), "the deleted text stays marked");
    }
}

/// A deleted return still ends the line on the page, so the text before it is at the end of its paragraph.
#[test]
fn a_return_before_a_deleted_return_follows() {
    let (mut s, id) = setup("Titlex\nLive");
    select(&mut s, &id, 0, 6);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    run(&mut s, "changes.track", json!({"on": true}));
    select(&mut s, &id, 5, 7);
    run(&mut s, "text.delete", json!({}));
    type_keys(&mut s, &["\n", "a"]);
    let st = story(&s, &id);
    assert_eq!(st.text, "Title\nax\nLive");
    assert_eq!(styles(st), ["Head", "Body", BASIC_PARAGRAPH]);
}

/// The empty last paragraph has no mark to hold a format. It stays plain through whatever comes before the typing.
#[test]
fn an_empty_last_paragraph_stays_plain_until_it_is_typed_in() {
    type Step = fn(&mut Session, &Value);
    let undo: Step = |s, _| {
        type_keys(s, &["a"]);
        run(s, "edit.undo", json!({}));
    };
    let undo_and_redo: Step = |s, _| {
        run(s, "edit.undo", json!({}));
        run(s, "edit.redo", json!({}));
    };
    let backspace: Step = |s, _| {
        type_keys(s, &["a"]);
        run(s, "text.delete", json!({}));
    };
    let leave_and_return: Step = |s, id| {
        select(s, id, 2, 2);
        select(s, id, 6, 6);
    };
    let restyle_the_title: Step = |s, id| {
        select(s, id, 2, 2);
        run(s, "style.paragraph.apply", json!({"name": "Head"}));
        select(s, id, 6, 6);
    };
    let accept_all: Step = |s, id| {
        run(s, "changes.acceptAll", json!({}));
        select(s, id, 6, 6);
    };
    for (name, step) in [
        ("undo", undo),
        ("undo and redo", undo_and_redo),
        ("Backspace", backspace),
        ("another caret", leave_and_return),
        ("the title's style again", restyle_the_title),
        ("Accept All", accept_all),
    ] {
        let (mut s, id) = setup("Title");
        select(&mut s, &id, 0, 5);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "style.character.create", json!({"name": "Emphasis", "chars": {"underline": true}}));
        run(&mut s, "style.character.apply", json!({"name": "Emphasis"}));
        run(&mut s, "type.char", json!({"size": 40}));
        select(&mut s, &id, 5, 5);
        type_keys(&mut s, &["\n"]);
        step(&mut s, &id);
        assert_eq!(story(&s, &id).text, "Title\n", "{name}");
        assert_eq!(*story(&s, &id).mark_format(6), CharFormat::default(), "{name}: the empty line's height");
        type_keys(&mut s, &["b"]);
        assert_eq!(*story(&s, &id).format_after(6), CharFormat::default(), "{name}");
        // Formatting the whole text reaches the empty paragraph too.
        run(&mut s, "text.delete", json!({}));
        select(&mut s, &id, 0, 6);
        run(&mut s, "type.char", json!({"size": 20}));
        let sized = CharFormat { over: CharAttrs { size: Some(20.0), ..CharAttrs::default() }, ..CharFormat::default() };
        assert_eq!(*story(&s, &id).mark_format(6), sized, "{name}");
    }
}

/// The empty last paragraph keeps the format of the text that was deleted from it, not that of the paragraph before.
#[test]
fn an_empty_last_paragraph_keeps_the_format_chosen_for_it() {
    let (mut s, id) = setup("Title");
    select(&mut s, &id, 0, 5);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    run(&mut s, "type.char", json!({"size": 40}));
    select(&mut s, &id, 5, 5);
    type_keys(&mut s, &["\n"]);
    run(&mut s, "type.char", json!({"underline": true}));
    type_keys(&mut s, &["a"]);
    let chosen = story(&s, &id).format_after(6).clone();
    assert_eq!((chosen.over.underline, chosen.over.size), (Some(true), None));
    run(&mut s, "text.delete", json!({}));
    select(&mut s, &id, 2, 2);
    select(&mut s, &id, 6, 6);
    type_keys(&mut s, &["b"]);
    assert_eq!(*story(&s, &id).format_after(6), chosen);
}

/// A new paragraph with nothing but tracked deletions in it is as empty as one without them.
#[test]
fn a_new_paragraph_before_tracked_deletions_stays_plain() {
    for text in ["Title more", "Title more\nNext"] {
        let (mut s, id) = setup(text);
        select(&mut s, &id, 0, 10);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "type.char", json!({"size": 40}));
        run(&mut s, "changes.track", json!({"on": true}));
        select(&mut s, &id, 5, 10);
        run(&mut s, "text.delete", json!({}));
        select(&mut s, &id, 5, 5);
        type_keys(&mut s, &["\n"]);
        select(&mut s, &id, 2, 2);
        select(&mut s, &id, 6, 6);
        type_keys(&mut s, &["b"]);
        assert_eq!(story(&s, &id).format_after(6).over.size, None, "{text:?}");
    }
}

/// Scaling the frame scales the empty last line from its own size, not from the size of the Return before it.
#[test]
fn a_scaled_frame_scales_the_empty_last_line_from_its_own_size() {
    for title in [0..5, 0..6, 5..6] {
        let (mut s, id) = setup("Title");
        select(&mut s, &id, 0, 5);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        select(&mut s, &id, 5, 5);
        type_keys(&mut s, &["\n"]);
        let story_id = StoryId(id.as_u64().unwrap());
        s.edit(|d, _| {
            d.story_mut(story_id).unwrap().format_chars(title.clone(), |f| f.over.size = Some(40.0));
            d.story_mut(story_id).unwrap().paras[1].mark = Some(Box::default());
            Ok(Value::Null)
        })
        .unwrap();
        let frame = story(&s, &id).frames[0].0;
        run(&mut s, "transform.scale", json!({"ids": [frame], "sx": 2.0}));
        let st = story(&s, &id);
        assert_eq!(st.format_after(title.start).over.size, Some(80.0), "{title:?}");
        assert_eq!(st.mark_format(6).over.size, Some(20.0), "Body's 10 pt, doubled: {title:?}");
    }
}

/// A table or a footnote started on the plain empty line doesn't take the title's formatting, and nor does what follows it.
#[test]
fn a_table_and_a_footnote_on_the_empty_line_are_plain() {
    for (cmd, params) in [("table.insert", json!({"rows": 1, "cols": 1})), ("footnote.insert", json!({}))] {
        let (mut s, id) = setup("Title");
        select(&mut s, &id, 0, 5);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "type.char", json!({"size": 40}));
        select(&mut s, &id, 5, 5);
        type_keys(&mut s, &["\n"]);
        run(&mut s, cmd, params);
        let st = story(&s, &id);
        assert!(st.text.len() > 6, "{cmd}: {:?}", st.text);
        assert!(st.runs().filter(|(r, _)| r.end > 6).all(|(_, f)| f.over.size.is_none()), "{cmd}: {:?}", st.chars);
    }
}

/// Accepting the deletion of a whole paragraph gives the text after it back as it was: that paragraph's Return typed
/// no line of its own to follow.
#[test]
fn a_return_before_a_deleted_paragraph_leaves_the_next_one_alone() {
    let (mut s, id) = setup("Old\nLive");
    select(&mut s, &id, 0, 8);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    run(&mut s, "changes.track", json!({"on": true}));
    select(&mut s, &id, 0, 4);
    run(&mut s, "text.delete", json!({}));
    select(&mut s, &id, 0, 0);
    type_keys(&mut s, &["\n"]);
    run(&mut s, "changes.acceptAll", json!({}));
    let st = story(&s, &id);
    assert_eq!(st.text, "\nLive");
    assert_eq!(styles(st), ["Head", "Head"]);
}

/// Conditions and XML tags say what the text is, so the new paragraph keeps them, as it does without a Next Style.
#[test]
fn the_new_paragraph_keeps_the_conditions_and_the_xml_tag() {
    for text in ["Title", "Title\nNext"] {
        let (mut s, id) = setup(text);
        run(&mut s, "condition.new", json!({"name": "Draft"}));
        let end = text.len().min(6);
        select(&mut s, &id, 0, end);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "type.char", json!({"size": 40}));
        run(&mut s, "condition.apply", json!({"name": "Draft"}));
        s.edit(|d, _| {
            let st = d.story_mut(StoryId(id.as_u64().unwrap())).unwrap();
            st.format_chars(0..end, |f| f.over.xml_tag = Some("title".into()));
            Ok(json!({}))
        })
        .unwrap();
        select(&mut s, &id, 5, 5);
        type_keys(&mut s, &["\n", "a"]);
        let st = story(&s, &id);
        assert_eq!(styles(st)[..2], ["Head", "Body"]);
        for at in 5..(end + 2).min(st.len()) {
            assert_eq!(st.format_after(at).over.conditions, Some(vec!["Draft".to_string()]), "{text:?}, byte {at}");
            assert_eq!(st.format_after(at).over.xml_tag.as_deref(), Some("title"), "{text:?}, byte {at}");
        }
        assert_eq!(st.format_after(6).over.size, None);
    }
}

/// A Return in an empty caption above its table makes a paragraph before the caption: the caption keeps its style.
#[test]
fn an_empty_caption_above_its_table_keeps_its_style() {
    for tracked in [false, true] {
        let (mut s, id) = setup("");
        select(&mut s, &id, 0, 0);
        let table = run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}))["table"].clone();
        run(&mut s, "table.options", json!({"story": id, "table": table, "caption": {"paragraphs": 1, "position": "before"}}));
        let at = story(&s, &id).paras.iter().position(|p| p.caption_of.is_some()).unwrap();
        let pos = story(&s, &id).para_ranges()[at].start;
        select(&mut s, &id, pos, pos);
        run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
        run(&mut s, "changes.track", json!({"on": tracked}));
        type_keys(&mut s, &["\n"]);
        let caption = story(&s, &id).paras.iter().find(|p| p.caption_of.is_some()).unwrap();
        assert_eq!(caption.style, "Head", "tracked: {tracked}");
    }
}

/// With Track Changes on, a Return over a selection goes after the deleted text, which can end in another paragraph.
/// The style it follows is still that of the paragraph it was typed in.
#[test]
fn a_tracked_return_over_two_paragraphs_follows_the_first() {
    let (mut s, id) = setup("Title more\nOld");
    for (name, at) in [("Head", 0), ("Note", 11)] {
        select(&mut s, &id, at, at);
        run(&mut s, "style.paragraph.apply", json!({"name": name}));
    }
    run(&mut s, "changes.track", json!({"on": true}));
    select(&mut s, &id, 5, 14);
    type_keys(&mut s, &["\n", "a"]);
    assert_eq!((story(&s, &id).text.as_str(), styles(story(&s, &id))), ("Title more\nOld\na", vec!["Head", "Note", "Body"]));
    run(&mut s, "changes.acceptAll", json!({}));
    assert_eq!((story(&s, &id).text.as_str(), styles(story(&s, &id))), ("Title\na", vec!["Head", "Body"]));
}

#[test]
fn apply_then_next_style_follows_the_chain_over_the_selection() {
    let (mut s, id) = setup("One\n\nThree\nFour\nFive");
    // From inside the first paragraph to inside the fourth; Note comes third and has no Next Style.
    run(&mut s, "style.paragraph.edit", json!({"name": "Body", "nextStyle": "Note"}));
    select(&mut s, &id, 1, 13);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head", "thenNextStyle": true}));
    assert_eq!(styles(story(&s, &id)), ["Head", "Body", "Note", "Note", BASIC_PARAGRAPH]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(styles(story(&s, &id)), [BASIC_PARAGRAPH; 5]);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    assert_eq!(styles(story(&s, &id)), ["Head", "Head", "Head", "Head", BASIC_PARAGRAPH]);

    // Clear Overrides reaches every paragraph of the selection.
    select(&mut s, &id, 0, 21);
    run(&mut s, "type.char", json!({"size": 40}));
    run(&mut s, "style.paragraph.apply", json!({"name": "Head", "thenNextStyle": true, "clearOverrides": true}));
    assert_eq!(styles(story(&s, &id)), ["Head", "Body", "Note", "Note", "Note"]);
    assert!(story(&s, &id).chars.iter().all(|r| r.format.over == CharAttrs::default()));
}

/// A story of the paragraphs Title (Head) and an empty one (Body), whose own format is `mark`.
fn with_mark(mark: CharFormat) -> (Session, Value) {
    let (mut s, id) = setup("Title");
    select(&mut s, &id, 0, 5);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    select(&mut s, &id, 5, 5);
    type_keys(&mut s, &["\n"]);
    let story_id = StoryId(id.as_u64().unwrap());
    s.edit(|d, _| {
        d.story_mut(story_id).unwrap().paras[1].mark = Some(Box::new(mark));
        Ok(Value::Null)
    })
    .unwrap();
    (s, id)
}

/// The names in the empty last line's own format follow the styles and conditions they name.
#[test]
fn the_empty_last_line_follows_its_character_style_and_condition() {
    let strong = || CharFormat { style: "Strong".into(), over: CharAttrs { conditions: Some(vec!["EU".into()]), ..CharAttrs::default() } };
    let (mut s, id) = with_mark(strong());
    run(&mut s, "style.character.create", json!({"name": "Strong", "chars": {"size": 24}}));
    run(&mut s, "condition.new", json!({"name": "EU"}));
    run(&mut s, "condition.options", json!({"name": "EU", "to": "Europe"}));
    assert_eq!(story(&s, &id).mark_format(6).over.conditions, Some(vec!["Europe".to_string()]));
    run(&mut s, "condition.delete", json!({"name": "Europe"}));
    assert_eq!(story(&s, &id).mark_format(6).over.conditions, None);

    run(&mut s, "style.character.delete", json!({"name": "Strong"}));
    let mark = story(&s, &id).mark_format(6).clone();
    assert_eq!((mark.style.as_str(), mark.over.size), (designcraft_doc::NO_CHAR_STYLE, Some(24.0)), "it keeps its look");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "style.character.create", json!({"name": "Loud", "chars": {"size": 50}}));
    run(&mut s, "style.character.delete", json!({"name": "Strong", "replaceWith": "Loud"}));
    assert_eq!(story(&s, &id).mark_format(6).style, "Loud");
}

/// What depends on the paragraph goes by the empty line's own paragraph, not by the one before it.
#[test]
fn the_empty_last_line_is_measured_by_its_own_paragraph() {
    let sized = |size| CharFormat { over: CharAttrs { size: Some(size), ..CharAttrs::default() }, ..CharFormat::default() };
    // Head is 30 pt and Body is 10 pt.
    let (mut s, id) = with_mark(sized(30.0));
    select(&mut s, &id, 0, 6);
    run(&mut s, "style.paragraph.apply", json!({"name": "Head"}));
    assert_eq!(story(&s, &id).mark_format(6).over.size, Some(30.0), "only Title took the style again");
    run(&mut s, "style.character.create", json!({"name": "Red", "chars": {"tracking": 5}}));
    run(&mut s, "style.character.apply", json!({"name": "Red"}));
    let mark = story(&s, &id).mark_format(6).clone();
    assert_eq!((mark.style.as_str(), mark.over.size), ("Red", Some(30.0)));

    let (mut s, id) = with_mark(CharFormat::default());
    let story_id = StoryId(id.as_u64().unwrap());
    run(&mut s, "layout.adjust", json!({"width": 1224, "height": 1584, "adjustFontSize": true}));
    let st = s.doc().unwrap().doc.story(story_id).unwrap();
    let (title, line) = (st.format_after(0).over.size.unwrap(), st.mark_format(6).over.size.unwrap());
    assert!(title > 30.0 && (title / 30.0 - line / 10.0).abs() < 0.01, "{title} {line}");
}

/// A frame pasted into another document brings the character style and the swatch that only its empty last line uses.
#[test]
fn a_pasted_frame_brings_what_only_its_empty_last_line_uses() {
    let over = CharAttrs { fill: Some("Brand".into()), ..CharAttrs::default() };
    let (mut s, id) = with_mark(CharFormat { style: "Strong".into(), over: over.clone() });
    run(&mut s, "style.character.create", json!({"name": "Strong", "chars": {"size": 24}}));
    s.edit(|d, _| {
        d.swatches.push(designcraft_color::Swatch::color("Brand", designcraft_color::Color::cmyk(0.9, 0.0, 0.4, 0.2)));
        Ok(Value::Null)
    })
    .unwrap();
    let frame = story(&s, &id).frames[0].0;
    run(&mut s, "selection.set", json!({"ids": [frame]}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "edit.paste", json!({}));
    let d = &s.doc().unwrap().doc;
    let st = d.stories.values().find(|st| st.text == "Title\n").unwrap();
    assert_eq!(st.mark_format(6).style, "Strong");
    assert!(d.styles.char_style("Strong").is_some());
    assert!(d.swatches.iter().any(|w| w.name == "Brand"));
}

/// Find Font sees the font that only the empty last line uses, and replaces it there.
#[test]
fn a_font_of_the_empty_last_line_is_found_and_replaced() {
    let over = CharAttrs { font_family: Some("Gone Sans".into()), ..CharAttrs::default() };
    let (mut s, id) = with_mark(CharFormat { over, ..CharFormat::default() });
    let to = s.doc().unwrap().doc.styles.resolve_para_style("Body").1.font_family;
    run(&mut s, "font.replace", json!({"family": "Gone Sans", "toFamily": to}));
    assert_eq!(story(&s, &id).mark_format(6).over.font_family.as_deref(), Some(to.as_str()));
}

/// Formatting warns about the empty last line's missing font only when it formats that line.
#[test]
fn a_missing_font_of_the_empty_last_line_is_named_only_when_it_is_formatted() {
    let over = CharAttrs { font_family: Some("Gone Sans".into()), ..CharAttrs::default() };
    let (mut s, id) = with_mark(CharFormat { over, ..CharFormat::default() });
    let mut style = |anchor| {
        select(&mut s, &id, anchor, 6);
        run(&mut s, "type.char", json!({"fontStyle": "Bold"})).to_string()
    };
    assert!(!style(5).contains("Gone Sans"), "the return of Title is all that was selected");
    assert!(style(0).contains("Gone Sans"));
}

/// Redefining a character style from the empty last line, or from text up to it, leaves that line without a value of its
/// own that would hide the next change of the style.
#[test]
fn redefining_a_character_style_reaches_the_empty_last_line() {
    for (anchor, on_title) in [(6, false), (0, true)] {
        let strong = || CharFormat { style: "Strong".into(), over: CharAttrs { size: Some(24.0), ..CharAttrs::default() } };
        let (mut s, id) = with_mark(strong());
        run(&mut s, "style.character.create", json!({"name": "Strong", "chars": {"tracking": 5}}));
        if on_title {
            let story_id = StoryId(id.as_u64().unwrap());
            s.edit(|d, _| {
                d.story_mut(story_id).unwrap().format_chars(0..5, |f| *f = strong());
                Ok(Value::Null)
            })
            .unwrap();
        }
        select(&mut s, &id, anchor, 6);
        run(&mut s, "style.character.redefine", json!({}));
        assert_eq!(s.doc().unwrap().doc.styles.char_style("Strong").unwrap().chars.size, Some(24.0));
        assert_eq!(story(&s, &id).mark_format(6).over.size, None);
        assert_eq!(story(&s, &id).format_after(0).over.size, None);
    }
}

/// The caret of an empty line in the middle takes the format of that line's return, so that is what a redefinition cleans.
#[test]
fn redefining_a_character_style_reaches_an_empty_line_in_the_middle() {
    let (mut s, id) = setup("a\n\nb");
    run(&mut s, "style.character.create", json!({"name": "Strong", "chars": {"tracking": 5}}));
    let story_id = StoryId(id.as_u64().unwrap());
    s.edit(|d, _| {
        let over = CharAttrs { size: Some(24.0), ..CharAttrs::default() };
        d.story_mut(story_id).unwrap().format_chars(2..3, |f| *f = CharFormat { style: "Strong".into(), over: over.clone() });
        Ok(Value::Null)
    })
    .unwrap();
    select(&mut s, &id, 2, 2);
    run(&mut s, "style.character.redefine", json!({}));
    assert_eq!(story(&s, &id).format_after(2).over.size, None);
}

/// A tracked deletion of the last line's text brings the line's own format back, so changes reach it meanwhile too.
#[test]
fn the_format_of_the_last_line_follows_changes_while_it_shows_text() {
    let (mut s, id) = setup("Title\nb");
    let story_id = StoryId(id.as_u64().unwrap());
    s.edit(|d, _| {
        let over = CharAttrs { conditions: Some(vec!["EU".into()]), size: Some(20.0), ..CharAttrs::default() };
        d.story_mut(story_id).unwrap().paras[1].mark = Some(Box::new(CharFormat { over, ..CharFormat::default() }));
        Ok(Value::Null)
    })
    .unwrap();
    run(&mut s, "condition.new", json!({"name": "EU"}));
    run(&mut s, "condition.options", json!({"name": "EU", "to": "Europe"}));
    let mark = |s: &Session| story(s, &id).paras[1].mark.as_deref().unwrap().over.clone();
    assert_eq!(mark(&s).conditions, Some(vec!["Europe".to_string()]));
    run(&mut s, "condition.delete", json!({"name": "Europe"}));
    assert_eq!(mark(&s).conditions, None);
    run(&mut s, "layout.adjust", json!({"width": 1224, "height": 1584, "adjustFontSize": true}));
    assert!(mark(&s).size.unwrap() > 20.0);
}
