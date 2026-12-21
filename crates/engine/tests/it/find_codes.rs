//! Find/Change codes: marker codes, the clipboard in Change to, and codes Change to refuses.
use designcraft_doc::{CellAddr, Selection, Story, StoryId, TextSel};
use designcraft_engine::Session;
use serde_json::json;

fn session(text: &str) -> (Session, StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let sid = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap();
    (s, StoryId(sid))
}

fn story(s: &Session, sid: StoryId) -> Story {
    s.doc().unwrap().doc.story(sid).unwrap().clone()
}

fn count(s: &mut Session, find: &str) -> usize {
    s.execute("find.find", &json!({"find": find})).unwrap().as_array().unwrap().len()
}

#[test]
fn marker_codes_find_their_markers_and_changing_one_removes_its_object() {
    let (mut s, sid) = session("Body text here.");
    // Later positions first, so each insert leaves the earlier positions where they were.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 14, "focus": 14})).unwrap();
    s.execute("index.addReference", &json!({"topic": "Text"})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
    let rect = s.execute("frame.create", &json!({"rect": [10, 10, 20, 20], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [rect], "story": sid.0, "pos": 0})).unwrap();
    for code in ["^F", "^I", "^a"] {
        assert_eq!(count(&mut s, code), 1, "{code}");
    }

    let before = story(&s, sid);
    let r = s.execute("find.change", &json!({"find": "^a", "change": ""})).unwrap();
    assert_eq!(r["count"], 1);
    let after = story(&s, sid);
    assert!(after.objects.len() < before.objects.len(), "the anchored object went with its marker");
    assert_eq!(count(&mut s, "^a"), 0);
    assert_eq!((count(&mut s, "^F"), count(&mut s, "^I")), (1, 1), "the other markers stay");
    s.execute("edit.undo", &json!({})).unwrap();
    let undone = story(&s, sid);
    assert_eq!((undone.text, undone.objects.len()), (before.text, before.objects.len()), "undo brings the object back");
}

#[test]
fn clipboard_code_puts_the_copy_into_each_match() {
    let (mut s, sid) = session("Bold x and x.");
    s.execute("find.change", &json!({"find": "Bold", "change": "", "attrs": {"fontStyle": "Italic", "underline": true}})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let copied = story(&s, sid).format_after(0).clone();
    assert_ne!(copied, story(&s, sid).format_after(5).clone(), "the copy is formatted unlike the text it replaces");

    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 2);
    let st = story(&s, sid);
    let copies: Vec<usize> = st.text.match_indices("Bold").map(|(i, _)| i).skip(1).collect();
    assert_eq!(copies.len(), 2, "{:?}", st.text);
    for at in copies {
        assert_eq!(st.format_after(at), &copied, "a copy at {at} keeps the copied formatting");
    }

    // Text on the system clipboard that isn't the copy made here goes in as that plain text.
    s.execute("edit.undo", &json!({})).unwrap();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c", "clipboard": "plain"})).unwrap();
    assert_eq!(r["count"], 2);
    let st = story(&s, sid);
    assert_eq!((st.text.matches("plain").count(), st.text.matches("Bold").count()), (2, 1), "{:?}", st.text);
    let at = st.text.find("plain").unwrap();
    assert_ne!(st.format_after(at), &copied);
}

#[test]
fn change_to_refuses_find_only_codes_and_changes_nothing() {
    let (mut s, sid) = session("a b");
    for (grep, change) in [(false, "^v"), (true, "~F")] {
        let e = s.execute("find.change", &json!({"find": "a", "change": change, "grep": grep})).unwrap_err().to_string();
        assert!(e.contains("can only be used in Find what"), "{change}: {e}");
    }
    assert_eq!(story(&s, sid).text, "a b");
}

fn tree_table_ids(st: &Story) -> Vec<u64> {
    st.tables.values().flat_map(|t| std::iter::once(t.id).chain(t.cells.iter().flat_map(|c| tree_table_ids(&c.text)))).collect()
}

/// Copy a table whose first cell holds a nested table, then paste it into a new story. Returns
/// that story and the pasted table.
fn paste_a_copied_nested_table(s: &mut Session, host: StoryId) -> (StoryId, u64) {
    s.execute("text.select", &json!({"story": host.0, "anchor": 4})).unwrap();
    let src = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    s.execute("table.selectTable", &json!({"table": src})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let sid = StoryId(s.execute("frame.create", &json!({"rect": [36, 320, 336, 760], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let outer = *story(s, sid).tables.keys().next().unwrap();
    (sid, outer)
}

fn type_in_cell(s: &mut Session, sid: StoryId, table: u64, col: usize, text: &str) {
    let text_sel = TextSel { cell: Some(CellAddr { table, row: 0, col }), ..TextSel::caret(sid, 0) };
    s.doc_mut().unwrap().selection = Selection { text: Some(text_sel), ..Default::default() };
    s.execute("text.insert", &json!({"text": text})).unwrap();
}

#[test]
fn clipboard_tables_changed_into_sibling_cells_get_ids_of_their_own_in_the_tree() {
    let (mut s, host) = session("Host");
    let (sid, _) = paste_a_copied_nested_table(&mut s, host);
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    // Each empty cell's own story would hand its copy the same ids.
    type_in_cell(&mut s, sid, table, 0, "x");
    type_in_cell(&mut s, sid, table, 1, "x");
    let before = tree_table_ids(&story(&s, sid)).len();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 2);

    let mut ids = tree_table_ids(&story(&s, sid));
    let all = ids.len();
    assert_eq!(all, before + 4, "each copy went in with its nested table: {ids:?}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "every table id in the story's tree is its own");
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn a_clipboard_change_that_would_nest_tables_too_deep_is_refused() {
    let (mut s, host) = session("Host");
    let (sid, _) = paste_a_copied_nested_table(&mut s, host);
    // Each table goes into the first cell of the one before: chain[k] is k + 1 deep.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    let chain: Vec<u64> = (0..7).map(|_| s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap()).collect();
    // The copy is two deep, so in a cell of a table 7 deep its nested table would be 9 deep.
    type_in_cell(&mut s, sid, chain[6], 1, "x");
    let before = serde_json::to_value(story(&s, sid)).unwrap();
    let err = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap_err().to_string();
    assert!(err.contains("tables nest at most 8 deep"), "{err}");
    assert_eq!(serde_json::to_value(story(&s, sid)).unwrap(), before, "the refused change changed nothing");
}

/// All Documents: a later document whose match would nest the copy too deep refuses the Change
/// before an earlier document changes.
#[test]
fn an_all_documents_clipboard_change_too_deep_in_a_later_document_changes_none() {
    let (mut s, host) = session("Host x");
    paste_a_copied_nested_table(&mut s, host);
    s.execute("file.new", &json!({})).unwrap();
    let deep = StoryId(s.execute("frame.create", &json!({"rect": [36, 36, 336, 760], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": deep.0, "anchor": 0})).unwrap();
    let chain: Vec<u64> = (0..7).map(|_| s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap()).collect();
    type_in_cell(&mut s, deep, chain[6], 1, "x");
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let before = serde_json::to_value(story(&s, host)).unwrap();
    let err = s.execute("find.change", &json!({"find": "x", "change": "^c", "scope": "allDocuments"})).unwrap_err().to_string();
    assert!(err.contains("tables nest at most 8 deep"), "{err}");
    assert_eq!(serde_json::to_value(story(&s, host)).unwrap(), before, "the first document is left as it was");
}

#[test]
fn a_clipboard_change_in_a_footnote_leaves_the_tables_out() {
    let (mut s, host) = session("Host");
    paste_a_copied_nested_table(&mut s, host);
    s.execute("text.select", &json!({"story": host.0, "anchor": 2})).unwrap();
    s.execute("footnote.insert", &json!({"text": "x"})).unwrap();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(r["clipboardObjectsLeftOut"], true, "{r}");
    s.doc().unwrap().doc.check().unwrap();
    let st = story(&s, host);
    assert!(st.notes.iter().all(|n| n.text.tables.is_empty()), "footnote text holds no table");
}

/// What a refused Change must leave as it was: the anchored objects, the footnotes, the story
/// text and the undo stack.
fn marker_state(s: &mut Session, sid: StoryId) -> (serde_json::Value, serde_json::Value, String, usize) {
    let anchored = s.execute("anchored.list", &json!({})).unwrap();
    let notes = s.execute("footnote.list", &json!({})).unwrap();
    (anchored, notes, story(s, sid).text, s.doc().unwrap().history.undo.len())
}

#[test]
fn a_glyph_change_to_a_marker_character_is_refused() {
    let (mut s, sid) = session("Q x");
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
    s.execute("type.char", &json!({"attrs": {"fontFamily": "Source Serif 4", "fontStyle": "Regular"}})).unwrap();
    let rect = s.execute("frame.create", &json!({"rect": [10, 10, 20, 20], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [rect], "story": sid.0, "pos": 3})).unwrap();
    let before = marker_state(&mut s, sid);
    let glyph = json!({"family": "Source Serif 4", "style": "Regular", "char": "Q"});
    for unicode in ["E00A", "E00E", "E100"] {
        let to = json!({"family": "Source Sans 3", "style": "Regular", "unicode": unicode});
        let e = s.execute("find.change", &json!({"glyph": glyph, "changeGlyph": to})).unwrap_err().to_string();
        assert!(e.contains("marker"), "{unicode}: {e}");
        assert_eq!(marker_state(&mut s, sid), before, "{unicode} changed nothing");
    }
    // A marker character is no glyph to search for either.
    let e = s.execute("find.find", &json!({"glyph": {"family": "Source Serif 4", "style": "Regular", "unicode": "E00E"}})).unwrap_err();
    assert!(e.to_string().contains("marker"), "{e}");
}

/// "Body \u{E00A}text here." with the note "A note.", and a session whose selection is in it.
fn body_with_a_note() -> (Session, StoryId) {
    let (mut s, sid) = session("Body text here.");
    s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    (s, sid)
}

fn note_texts(s: &mut Session) -> Vec<String> {
    let l = s.execute("footnote.list", &json!({})).unwrap();
    l.as_array().unwrap().iter().map(|n| n["text"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_group_that_keeps_a_footnote_reference_keeps_its_note() {
    // Change All in Document and Story scope (the latter with a Change Format on the match), and
    // Change on the match Find Next selected.
    for (scope, attrs, found) in [("document", json!(null), false), ("story", json!({"underline": true}), false), ("story", json!(null), true)] {
        let (mut s, sid) = body_with_a_note();
        let mut p = json!({"find": r"\s+(~F)", "grep": true, "change": "$1", "scope": scope, "attrs": attrs});
        if found {
            s.execute("find.next", &p).unwrap();
            p["found"] = json!(true);
        }
        let r = s.execute("find.change", &p).unwrap();
        assert_eq!(r["count"], 1, "{scope} {found}");
        assert_eq!(note_texts(&mut s), ["A note."], "{scope} {found}: the note keeps its text");
        assert_eq!(count(&mut s, "^F"), 1, "{scope} {found}: one reference for the one note");
        assert_eq!(story(&s, sid).text, "Body\u{E00A}text here.", "{scope} {found}");
        s.doc().unwrap().doc.check().unwrap();
    }

    // Of two references in the match, the one `$2` keeps keeps its note; the other goes with its own.
    let (mut s, sid) = session("Body text here.");
    for (at, text) in [(10, "Second."), (5, "First.")] {
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("footnote.insert", &json!({"text": text})).unwrap();
    }
    let r = s.execute("find.change", &json!({"find": r"(~F)text (~F)", "grep": true, "change": "$2"})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(note_texts(&mut s), ["Second."]);
    assert_eq!(story(&s, sid).text, "Body \u{E00A}here.");
    s.doc().unwrap().doc.check().unwrap();

    // A marker character Change to doesn't take from the found text is refused, in either tab;
    // a group that repeats a marker, reorders two or takes one from outside the match too.
    let (mut s, sid) = body_with_a_note();
    let before = marker_state(&mut s, sid);
    for (find, grep, change) in [("here", false, "x\u{E00E}"), ("here", true, "\u{E00A}"), (r"(~F)t", true, "$1$1"), (r"(?<=(~F))t", true, "$1")] {
        let e = s.execute("find.change", &json!({"find": find, "grep": grep, "change": change}));
        assert!(e.as_ref().is_err_and(|e| e.to_string().contains("marker")), "{find} → {change:?}: {e:?}");
        assert_eq!(marker_state(&mut s, sid), before, "{find} → {change:?} changed nothing");
    }
    // Stand-alone markers (a page number, a section marker) are inserted as they are.
    let r = s.execute("find.change", &json!({"find": "here", "change": "^N^x"})).unwrap();
    assert_eq!(r["count"], 1);
    assert!(story(&s, sid).text.contains("\u{E000}\u{E001}"));
}

/// A Change All that one document refuses (a group repeating a footnote reference) changes no
/// document, the ones before it included.
#[test]
fn an_all_documents_change_refused_in_a_later_document_changes_none() {
    let (mut s, first) = session("at");
    s.execute("file.new", &json!({})).unwrap();
    let sid = StoryId(
        s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Body text here."})).unwrap()["story"]
            .as_u64()
            .unwrap(),
    );
    s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let e = s.execute("find.change", &json!({"find": r"(~F)?t", "grep": true, "change": "$1$1", "scope": "allDocuments"}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("marker")), "{e:?}");
    assert_eq!(story(&s, first).text, "at", "the first document is left as it was");
}

#[test]
fn a_group_that_keeps_a_table_anchor_keeps_its_table() {
    let (mut s, sid) = session("Host");
    s.execute("text.select", &json!({"story": sid.0, "anchor": 4})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    type_in_cell(&mut s, sid, table, 0, "cell");
    let r = s.execute("find.change", &json!({"find": r"(\x{E009})", "grep": true, "change": "$1"})).unwrap();
    assert_eq!(r["count"], 1);
    let st = story(&s, sid);
    assert_eq!(st.tables.len(), 1, "{:?}", st.text);
    assert_eq!(st.tables.values().next().unwrap().cells[0].text.text, "cell", "the table keeps its cells");
    s.doc().unwrap().doc.check().unwrap();
}

/// Type on a path holds no table: a formatted clipboard copy that Change puts there brings its
/// tables in as their text, as a paste does, and says so.
#[test]
fn find_change_clipboard_brings_a_table_into_path_text_as_text() {
    let (mut s, sid) = session("");
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    type_in_cell(&mut s, sid, table, 0, "Alpha");
    let a = story(&s, sid).text.find(designcraft_doc::TABLE_ANCHOR).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": a, "focus": a + designcraft_doc::TABLE_ANCHOR.len_utf8()})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let line = s.execute("line.create", &json!({"a": [72, 520], "b": [420, 520]})).unwrap()["id"].clone();
    let path = StoryId(s.execute("type.onPath", &json!({"id": line, "text": "Along the line"})).unwrap()["story"].as_u64().unwrap());

    let r = s.execute("find.change", &json!({"find": "line", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 1, "{r}");
    assert!(r["tablesAsText"].as_u64().is_some_and(|n| n > 0) && r["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    let st = story(&s, path);
    assert!(st.tables.is_empty() && !st.text.contains(designcraft_doc::TABLE_ANCHOR), "{:?}", st.text);
    assert!(st.text.contains("Alpha"), "{:?}", st.text);
    let lines = s.execute("story.get", &json!({"story": path.0})).unwrap()["lines"].as_u64().unwrap();
    assert!(lines > 0, "the path's text is set");
    s.doc().unwrap().doc.check().unwrap();
}

/// "Body text here." with one marker of `kind` put in after "Body " (a table: its anchor in a
/// paragraph of its own there), and the caret at the story's start.
fn body_with_marker(kind: &str) -> (Session, StoryId) {
    let (mut s, sid) = session("Body text here.");
    s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
    match kind {
        "footnote" => s.execute("footnote.insert", &json!({"text": "A note."})),
        "endnote" => s.execute("endnote.insert", &json!({"text": "An end."})),
        "object" => {
            let f = s.execute("frame.create", &json!({"rect": [10, 10, 60, 40], "content": "text", "text": "zz"})).unwrap()["id"].clone();
            s.execute("anchored.insert", &json!({"ids": [f], "story": sid.0, "pos": 5}))
        }
        "table" => s.execute("table.insert", &json!({"rows": 1, "cols": 2})),
        "variable" => s.execute("variables.insert", &json!({"name": "File Name"})),
        _ => s.execute("index.addReference", &json!({"topic": "Text"})),
    }
    .unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    (s, sid)
}

/// How many markers of the kind `marker` matches are in `text`.
fn markers(text: &str, marker: &dyn Fn(char) -> bool) -> usize {
    text.chars().filter(|&c| marker(c)).count()
}

/// What the story's markers carry: notes, endnotes, anchored objects, index references, tables.
fn payloads(st: &Story) -> serde_json::Value {
    json!({"notes": st.notes, "endnotes": st.endnotes, "objects": st.objects, "index": st.index_refs, "tables": st.tables})
}

/// The story `sid` is drawn: it all fits, has lines, every table anchor is alone in its
/// paragraph, and the document checks out.
fn drawn(s: &mut Session, sid: StoryId) -> Result<(), String> {
    let got = s.execute("story.get", &json!({"story": sid.0})).map_err(|e| e.to_string())?;
    if !got["overset"].is_null() || got["lines"].as_u64().unwrap_or(0) == 0 {
        return Err(format!("not all set: overset {} lines {}", got["overset"], got["lines"]));
    }
    let text = story(s, sid).text;
    if let Some(p) = text.split('\n').find(|p| p.contains(designcraft_doc::TABLE_ANCHOR) && *p != "\u{E009}") {
        return Err(format!("text in a table anchor's paragraph: {p:?} in {text:?}"));
    }
    s.doc().unwrap().doc.check().map_err(|e| format!("check: {e}"))
}

/// One row: a Change through `entry` in `scope` with `find`/`change` over a story holding one
/// marker of `kind` (`pattern` finds it). The story stays drawn, a kept marker keeps what it
/// carries (one not kept goes with it), and Find and Find Next still work.
fn marker_row(kind: &str, pattern: &str, find: &str, change: &str, kept: bool, entry: &str, scope: &str) -> Result<(), String> {
    let (mut s, sid) = body_with_marker(kind);
    let marker: Box<dyn Fn(char) -> bool> = match kind {
        "variable" => Box::new(|c| ('\u{E100}'..='\u{E1FF}').contains(&c)),
        "footnote" => Box::new(|c| c == '\u{E00A}'),
        "endnote" => Box::new(|c| c == '\u{E00F}'),
        "object" => Box::new(|c| c == '\u{E00E}'),
        "table" => Box::new(|c| c == '\u{E009}'),
        _ => Box::new(|c| c == '\u{E00D}'),
    };
    let before = story(&s, sid);
    let had = markers(&before.text, &marker);
    let mut run = |cmd: &str, p: &serde_json::Value| s.execute(cmd, p).map_err(|e| format!("{cmd} {p}: {e}"));
    let p = json!({"find": find, "grep": true, "change": change, "scope": scope});
    if entry == "changeAll" {
        let r = run("find.change", &p)?;
        if r["count"].as_u64().unwrap_or(0) == 0 {
            return Err(format!("Change All changed nothing: {r}"));
        }
    } else {
        if run("find.next", &p)?.is_null() {
            return Err("Find Next found nothing".into());
        }
        let mut found = p.clone();
        found["found"] = json!(true);
        let r = run("find.change", &found)?;
        if r["count"] != 1 {
            return Err(format!("Change changed {r}"));
        }
        if entry == "changeFind" {
            run("find.next", &p)?;
        }
        if entry == "nextAfterChange" {
            for _ in 0..8 {
                if run("find.next", &p)?.is_null() {
                    break;
                }
            }
        }
    }
    let n = run("find.find", &json!({"find": pattern, "grep": true}))?.as_array().map_or(0, Vec::len);
    run("find.next", &p)?;
    drawn(&mut s, sid)?;
    let after = story(&s, sid);
    let left = markers(&after.text, &marker);
    let want = if kept { had } else { had - 1 };
    if left != want || n != want {
        return Err(format!("{left} markers in the text and {n} found, not {want}: {:?}", after.text));
    }
    if kept && payloads(&after) != payloads(&before) {
        return Err(format!("what the marker carries changed: {} → {}", payloads(&before), payloads(&after)));
    }
    if !kept && payloads(&after) == payloads(&before) && kind != "variable" {
        return Err("a marker that went left what it carries".into());
    }
    Ok(())
}

/// A Change over a marker, through every entry point and scope: the text it puts in is drawn
/// (none of it in a table anchor's paragraph), a kept marker keeps its object, note, table or
/// variable, a marker not kept goes with it, and the next Find and Find Next work.
#[test]
fn a_change_over_a_marker_keeps_the_text_drawn_its_object_and_the_next_find() {
    let kinds = [
        ("footnote", "~F"),
        ("endnote", r"\x{E00F}"),
        ("object", "~a"),
        ("table", r"\x{E009}"),
        ("variable", r"[\x{E100}-\x{E1FF}]"),
        ("index", "~I"),
    ];
    // (find with M for the marker's pattern, change, whether the marker is kept)
    let changes = [("M", "$0", true), ("(M)", "<$1>", true), (r"(M[\s\S])", r"\U$1", true), (r"M[\s\S]", "T", false)];
    let mut failed = Vec::new();
    for (kind, pattern) in kinds {
        for (find, change, kept) in changes {
            let find = find.replace('M', pattern);
            for entry in ["change", "changeFind", "changeAll", "nextAfterChange"] {
                for scope in ["story", "document"] {
                    if let Err(e) = marker_row(kind, pattern, &find, change, kept, entry, scope) {
                        failed.push(format!("{kind} {find} → {change} {entry} {scope}: {e}"));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} of 192 rows failed:\n{}", failed.len(), failed.join("\n"));
}

/// Change All doesn't count or edit the story of an anchored frame that an earlier edit of the
/// same Change deleted with its object.
#[test]
fn change_all_skips_the_story_of_an_anchored_frame_it_deleted() {
    let (mut s, sid) = session("a b");
    let f = s.execute("frame.create", &json!({"rect": [10, 10, 60, 40], "content": "text", "text": "zz"})).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [f], "story": sid.0, "pos": 1})).unwrap();
    let r = s.execute("find.change", &json!({"find": r"a\x{E00E}|zz", "grep": true, "change": "Q"})).unwrap();
    assert_eq!(r["count"], 1, "{r}");
    assert_eq!(story(&s, sid).text, "Q b");
    assert_eq!(s.execute("anchored.list", &json!({})).unwrap().as_array().map(Vec::len), Some(0));
}

/// Text a Change puts against a table anchor it didn't match (through a lookaround, or by
/// replacing the return beside it) starts a paragraph of its own, so it is drawn.
#[test]
fn text_a_change_puts_beside_a_table_anchor_starts_a_paragraph() {
    for (find, change) in [(r"(?<=\x{E009})", "x"), (r"\r(?=\x{E009})", "x"), (r"(?<=\x{E009})\r", "x")] {
        let (mut s, sid) = body_with_marker("table");
        let r = s.execute("find.change", &json!({"find": find, "grep": true, "change": change})).unwrap();
        assert_eq!(r["count"], 1, "{find}: {r}");
        drawn(&mut s, sid).unwrap_or_else(|e| panic!("{find}: {e}"));
        let st = story(&s, sid);
        assert!(st.tables.len() == 1 && st.text.contains('x'), "{find}: {:?}", st.text);
    }
}

/// A Change that deletes a table and the returns on both sides of it joins the text around it:
/// no return is kept for an anchor that the same Change deletes.
#[test]
fn a_change_that_deletes_a_table_and_its_returns_joins_the_text() {
    let (mut s, sid) = body_with_marker("table");
    let r = s.execute("find.change", &json!({"find": r"\x{E009}|\r", "grep": true, "change": ""})).unwrap();
    assert_eq!(r["count"], 3, "{r}");
    let st = story(&s, sid);
    assert!(st.tables.is_empty() && !st.text.contains('\n'), "{:?}", st.text);
    s.doc().unwrap().doc.check().unwrap();
}
