//! #4907: a paste names the shortcuts of incoming styles that a style of the document already has.

use serde_json::{Value, json};

use crate::Session;

const CHORD: &str = "Ctrl+Alt+1";

/// The first document: a text frame with the paragraph style "Body", then a table whose first cell
/// has the cell style "Shaded". Each style has a shortcut.
struct Source {
    s: Session,
    frame: u64,
    story: u64,
}

fn source() -> Source {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [36, 36, 336, 300], "content": "text", "text": "Words\n"})).unwrap();
    let (frame, story) = (made["id"].as_u64().unwrap(), made["story"].as_u64().unwrap());
    s.execute("style.paragraph.create", &json!({"name": "Body", "shortcut": CHORD})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "shortcut": "Ctrl+Alt+2"})).unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 5})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Body"})).unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 6, "focus": 6})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "row": 0, "col": 0})).unwrap();
    Source { s, frame, story }
}

/// A new document, where other styles hold both shortcuts if `taken`, with a table in a text frame
/// and an empty frame.
fn target(s: &mut Session, taken: bool) -> (u64, u64) {
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    if taken {
        s.execute("style.character.create", &json!({"name": "Holder", "shortcut": CHORD})).unwrap();
        s.execute("style.character.create", &json!({"name": "Holder 2", "shortcut": "Ctrl+Alt+2"})).unwrap();
    }
    let empty = s.execute("frame.create", &json!({"rect": [350, 36, 550, 300]})).unwrap()["id"].as_u64().unwrap();
    let story =
        s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text", "text": "Here"})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 4, "focus": 4})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    (empty, story)
}

/// The names among "Body" and "Shaded" that the warnings of `result` are about, in order.
fn named(result: &Value) -> Vec<&str> {
    let warnings = result.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    warnings.flat_map(|w| ["Body", "Shaded"].into_iter().filter(move |name| w.contains(&format!("`{name}`: shortcut")))).collect()
}

#[test]
fn every_paste_names_the_shortcuts_it_leaves_behind() {
    #[derive(Clone, Copy, Debug)]
    enum Way {
        Objects,
        ObjectsInFrame,
        ObjectsInText,
        Text,
        TextAsFrame,
        FoundText,
        Cells,
        Rows,
        Pages,
    }
    use Way::*;
    for (way, lost) in [
        (Objects, &["Shaded", "Body"][..]),
        (ObjectsInFrame, &["Shaded", "Body"]),
        (ObjectsInText, &["Shaded", "Body"]),
        (Text, &["Body"]),
        (TextAsFrame, &["Body"]),
        (FoundText, &["Body"]),
        (Cells, &["Shaded"]),
        (Rows, &["Shaded"]),
        (Pages, &["Shaded", "Body"]),
    ] {
        for taken in [true, false] {
            let Source { mut s, frame, story } = source();
            match way {
                Objects | ObjectsInFrame | ObjectsInText => s.execute("selection.set", &json!({"ids": [frame]})).unwrap(),
                Text | TextAsFrame | FoundText => s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 5})).unwrap(),
                Cells => s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap(),
                Rows | Pages => s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap(),
            };
            let copied = s.execute("edit.copy", &json!({})).unwrap()["text"].clone();
            let (empty, here) = target(&mut s, taken);
            let result = match way {
                Objects | TextAsFrame => {
                    s.execute("selection.set", &json!({"ids": []})).unwrap();
                    s.execute("edit.paste", &if matches!(way, Objects) { json!({}) } else { json!({"text": copied}) })
                }
                ObjectsInFrame => s.execute("edit.pasteInto", &json!({"id": empty})),
                ObjectsInText | Text => {
                    s.execute("text.select", &json!({"story": here, "anchor": 0, "focus": 0})).unwrap();
                    s.execute("edit.paste", &json!({}))
                }
                FoundText => s.execute("find.change", &json!({"find": "Here", "change": "^c", "scope": "document"})),
                Cells => {
                    s.execute("table.select", &json!({"rows": [1, 1], "cols": [1, 1]})).unwrap();
                    s.execute("edit.paste", &json!({"text": copied}))
                }
                Rows => s.execute("table.pasteAfter", &json!({})),
                Pages => s.execute("layout.pages.copyFromDocument", &json!({"document": 0, "pages": "1"})),
            }
            .unwrap_or_else(|e| panic!("{way:?}: {e}"));
            assert_eq!(named(&result), if taken { lost } else { &[] }, "{way:?}, taken {taken}: {result}");
            let list = s.execute("style.list", &json!({})).unwrap();
            for &style in lost {
                let kind = if style == "Body" { "paragraph" } else { "cell" };
                assert_eq!(list["shortcuts"][kind].get(style).is_some(), !taken, "{way:?}, {style}: {list}");
            }
        }
    }
}

/// Find/Change names them once for all documents, and names none when nothing was changed.
#[test]
fn find_change_names_the_shortcuts_of_every_document_it_changed() {
    let Source { mut s, frame: _, story } = source();
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 5})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    for _ in 0..2 {
        target(&mut s, true);
    }
    let all = json!({"find": "Here", "change": "^c", "scope": "allDocuments"});
    let result = s.execute("find.change", &all).unwrap();
    assert_eq!((result["count"].as_u64(), named(&result)), (Some(2), vec!["Body"]), "{result}");

    // A copy that holds a table can't go inside another table's caption: the match is left alone.
    let Source { mut s, frame: _, story } = source();
    let end = s.doc().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text.len();
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": end})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let (_, here) = target(&mut s, true);
    s.execute("table.options", &json!({"caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    let caption = s.doc().unwrap().doc.story(designcraft_doc::StoryId(here)).unwrap().para_ranges()[2].start;
    s.execute("text.select", &json!({"story": here, "anchor": caption, "focus": caption})).unwrap();
    s.execute("text.insert", &json!({"text": "Caption"})).unwrap();
    let result = s.execute("find.change", &json!({"find": "apt", "change": "^c", "scope": "document"})).unwrap();
    assert_eq!((result["count"].as_u64(), named(&result)), (Some(0), Vec::new()), "{result}");
}
