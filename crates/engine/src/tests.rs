use serde_json::json;

use super::*;

mod autosize;
mod file_guard;
mod idml;
mod ime;
mod linked_paths;
mod params;
mod roots;
mod table;
mod table_nesting;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s
}

#[test]
fn create_frame_type_and_undo() {
    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Hello, world"})).unwrap();
    let st = s.execute("story.get", &json!({"story": sid})).unwrap();
    assert_eq!(st["text"], "Hello, world");
    s.execute("text.delete", &json!({})).unwrap();
    assert_eq!(s.execute("story.get", &json!({"story": sid})).unwrap()["text"], "Hello, worl");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("story.get", &json!({"story": sid})).unwrap()["text"], "Hello, world");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().doc.stories.is_empty());
}

/// Content › Unassigned on an empty graphic frame leaves only its lines: a selection click inside
/// it passes through, while placing into it still finds it. Content › Graphic makes it a
/// placeholder picked across its area again. Each is one undo step.
#[test]
fn unassigned_content_makes_an_empty_graphic_frame_click_through() {
    let mut s = session();
    let id = designcraft_doc::ItemId(
        s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "graphic"})).unwrap()["id"].as_u64().unwrap(),
    );
    let inside = s.doc().unwrap().doc.item(id).unwrap().bounds().center();
    let picked = |s: &Session| s.doc().unwrap().doc.pick_stack(designcraft_doc::SpreadRef::Doc(0), inside, 2.0, &[]).next() == Some(id);
    let hit = |s: &Session| s.doc().unwrap().doc.hit_stack(designcraft_doc::SpreadRef::Doc(0), inside, 2.0).next() == Some(id);
    assert!(picked(&s) && hit(&s));
    s.execute("object.content", &json!({"type": "unassigned"})).unwrap();
    assert!(!picked(&s), "a click inside passes through");
    assert!(hit(&s), "placing into it still finds it");
    s.execute("object.content", &json!({"type": "graphic"})).unwrap();
    assert!(picked(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!picked(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(picked(&s));

    // A text frame made unassigned, then graphic, becomes an empty graphic frame too.
    let text = s.execute("frame.create", &json!({"rect": [36, 300, 300, 460], "content": "text"})).unwrap()["id"].clone();
    let at = s.doc().unwrap().doc.item(designcraft_doc::ItemId(text.as_u64().unwrap())).unwrap().bounds().center();
    let picks_text =
        |s: &Session| s.doc().unwrap().doc.pick_stack(designcraft_doc::SpreadRef::Doc(0), at, 2.0, &[]).next().map(|i| i.0) == text.as_u64();
    s.execute("object.content", &json!({"ids": [text], "type": "unassigned"})).unwrap();
    assert!(!picks_text(&s), "an emptied text frame is only lines");
    s.execute("object.content", &json!({"ids": [text], "type": "graphic"})).unwrap();
    assert!(picks_text(&s), "and a graphic frame again");
}

#[test]
fn undo_restores_the_selection_from_before_the_command() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [36, 36, 100, 100]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200, 36, 300, 100]})).unwrap()["id"].as_u64().unwrap();
    let sel = |s: &Session| s.doc().unwrap().selection.items.iter().map(|i| i.0).collect::<Vec<_>>();
    assert_eq!(sel(&s), vec![b]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(sel(&s), vec![a]);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(sel(&s), vec![b]);
}

#[test]
fn smart_quotes_and_formatting() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
    s.execute("text.insert", &json!({"text": "\"hi\" it's"})).unwrap();
    let t = s.execute("document.inspect", &json!({})).unwrap();
    let sid = t["stories"][0]["id"].as_u64().unwrap();
    assert_eq!(s.execute("story.get", &json!({"story": sid})).unwrap()["text"], "\u{201C}hi\u{201D} it\u{2019}s");
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 4})).unwrap();
    s.execute("type.char", &json!({"attrs": {"size": 24, "fontStyle": "Bold"}})).unwrap();
    let a = s.execute("type.selectionAttrs", &json!({})).unwrap();
    assert_eq!(a["chars"]["size"], 24.0);
    s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
    assert_eq!(s.execute("type.selectionAttrs", &json!({})).unwrap()["para"]["align"], "center");
}

/// Issue #919: with Cmd held, a press with the Type (or any drawing) tool selects and drags like
/// the Selection tool, and the chosen tool stays.
#[test]
fn cmd_held_press_borrows_the_selection_tool_for_one_gesture() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    let fid = r["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    s.set_tool("type");
    let cmd = Mods { cmd: true, ..Mods::default() };
    // Cmd-press on the frame selects it as an object (no caret) and a Cmd-drag moves it.
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0).with_mods(cmd), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.items, vec![designcraft_doc::ItemId(fid)]);
    assert!(s.doc().unwrap().selection.text.is_none(), "no caret: the Selection tool was borrowed");
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0).with_mods(cmd), v).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(fid)).unwrap().bounds().x0, 150.0, "moved by the drag");
    assert_eq!(s.tool_id(), "type", "the chosen tool stays");
    assert!(s.temp_tool.is_none(), "the borrowed tool is gone on release");
    // The next plain press is the Type tool's again: a caret in the frame.
    s.pointer(&PointerEvent::new(PointerKind::Down, 200.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0), v).unwrap();
    assert!(s.doc().unwrap().selection.text.is_some(), "a plain press places the caret");
    // Cmd with the Selection tool itself borrows nothing (Cmd-click selects through, as before).
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 200.0, 150.0).with_mods(cmd), v).unwrap();
    assert!(s.temp_tool.is_none());
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0).with_mods(cmd), v).unwrap();
    s.set_tool("pen");
    s.pointer(&PointerEvent::new(PointerKind::Down, 200.0, 150.0).with_mods(cmd), v).unwrap();
    assert_eq!(s.temp_tool.as_ref().map(|t| t.id()), Some("selection"));
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0).with_mods(cmd), v).unwrap();
    assert_eq!(s.tool_id(), "pen");
}

/// Cmd borrows whichever selection tool was chosen last, whatever the chosen tool is.
#[test]
fn cmd_borrows_the_last_used_selection_tool() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let cmd = Mods { cmd: true, ..Mods::default() };
    let borrowed = |s: &mut Session| {
        s.pointer(&PointerEvent::new(PointerKind::Down, 400.0, 400.0).with_mods(cmd), v).unwrap();
        let id = s.temp_tool.as_ref().map(|t| t.id());
        s.pointer(&PointerEvent::new(PointerKind::Up, 400.0, 400.0).with_mods(cmd), v).unwrap();
        id
    };
    s.set_tool("directSelection");
    s.set_tool("rectangle");
    assert_eq!(borrowed(&mut s), Some("directSelection"));
    s.set_tool("selection");
    s.set_tool("rectangle");
    assert_eq!(borrowed(&mut s), Some("selection"));
    s.set_tool("directSelection");
    s.set_tool("pen");
    assert_eq!(borrowed(&mut s), Some("directSelection"));
}

/// Escape during a drag puts the selection back to what it was at the press, also when the press
/// itself selected the object (or its frame) before the drag began.
#[test]
fn escape_in_a_drag_restores_the_selection_from_the_press() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    let fid = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    let x0 = |s: &Session| s.doc().unwrap().doc.item(fid).unwrap().bounds().x0;
    let before = x0(&s);
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    assert_ne!(x0(&s), before, "the drag moved it");
    assert_eq!(s.doc().unwrap().selection.items, vec![fid]);
    assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
    assert_eq!(x0(&s), before);
    assert!(s.doc().unwrap().selection.items.is_empty(), "the press selected it; Escape goes back to nothing selected");
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0), v).unwrap();
    assert_eq!(x0(&s), before, "the release commits nothing");
    assert!(s.doc().unwrap().selection.items.is_empty());
}

/// A drag that carries on after another document became active is cancelled in the document it
/// began in, and the other document's own gesture is not the one Escape ends.
#[test]
fn escape_after_a_document_switch_cancels_the_drag_in_its_own_document() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    let fid = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    let moved = s.doc().unwrap().doc.item(fid).unwrap().bounds().x0;
    assert!(s.doc().unwrap().interaction.is_some());
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    assert_eq!(s.docs.len(), 2);
    // A dialog's preview open in the new document is not the drag's to end.
    s.begin_interaction("Dialog").unwrap();
    assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
    assert!(s.docs[0].interaction.is_none(), "the drag's own document is rolled back");
    assert!(s.docs[0].doc.item(fid).unwrap().bounds().x0 < moved, "the move is undone there");
    assert!(s.docs[1].interaction.is_some(), "the other document's preview is left alone");
}

/// A command that edits while a drag is open ends the drag first, as its release would: Escape
/// afterwards, and the release, leave both the move and the command's edit in place, each its own
/// undo step.
#[test]
fn a_command_during_a_drag_settles_it_and_escape_does_not_drop_the_edit() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    let fid = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    let x0 = |s: &Session| s.doc().unwrap().doc.item(fid).unwrap().bounds().x0;
    let start = x0(&s);
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    let moved = x0(&s);
    assert_ne!(moved, start);
    assert!(s.doc().unwrap().interaction.is_some());
    s.execute("transform.move", &json!({"ids": [fid.0], "dx": 7, "dy": 0})).unwrap();
    assert!(s.doc().unwrap().interaction.is_none(), "the drag ended before the command");
    let nudged = x0(&s);
    assert!((nudged - (moved + 7.0)).abs() < 1e-6, "{moved} → {nudged}");
    // The drag's later events and its Escape do nothing more.
    s.pointer(&PointerEvent::new(PointerKind::Drag, 220.0, 150.0), v).unwrap();
    assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
    s.pointer(&PointerEvent::new(PointerKind::Up, 220.0, 150.0), v).unwrap();
    assert_eq!(x0(&s), nudged, "the command's edit stays");
    // The command is a step of its own, then the move.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(x0(&s), moved);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(x0(&s), start);
    // A later drag works as usual.
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    assert_ne!(x0(&s), start);
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
}

/// The move a drag previewed is no transform to repeat once Escape cancelled it, also from another
/// document; a transform recorded in the other document since stays.
#[test]
fn escape_after_a_document_switch_takes_the_cancelled_move_out_of_transform_again() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    assert!(!s.transforms.0.is_empty(), "the drag's move is recorded for Transform Again");
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap();
    assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
    assert!(s.docs[0].interaction.is_none(), "the drag's own document is rolled back");
    assert!(s.transforms.0.is_empty(), "the cancelled move is not repeated: {:?}", s.transforms.0);
    assert!(s.execute("transform.again", &json!({})).is_err());

    // A transform recorded in the active document since is not the cancelled gesture's.
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 170.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("transform.move", &json!({"ids": [b], "dx": 10, "dy": 0})).unwrap();
    assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
    assert!(s.docs[0].interaction.is_none());
    assert_eq!(s.transforms.0.len(), 1, "B's own move stays");
}

/// A tool's Cancel ends the gesture the tool began, not a dialog's open preview.
#[test]
fn a_tool_cancel_leaves_a_dialog_preview_open() {
    let mut s = session();
    s.begin_interaction("Dialog").unwrap();
    s.run_actions(vec![designcraft_tools::Action::Cancel]).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    assert!(s.run_actions(vec![designcraft_tools::Action::Begin("Move".into())]).is_err(), "the dialog's preview refuses the gesture");
    s.run_actions(vec![designcraft_tools::Action::Cancel]).unwrap();
    assert!(s.doc().unwrap().interaction.is_some(), "the refused gesture's cancel leaves the dialog alone");
    s.cancel_interaction();
    assert!(s.doc().unwrap().interaction.is_none());
}

#[test]
fn tool_gesture_creates_one_undo_step() {
    let mut s = session();
    s.set_tool("rectangle");
    let v = ViewInfo::at_zoom(1.0);
    use designcraft_tools::{PointerEvent, PointerKind};
    s.pointer(&PointerEvent::new(PointerKind::Down, 10.0, 10.0), v).unwrap();
    for i in 1..10 {
        s.pointer(&PointerEvent::new(PointerKind::Drag, 10.0 + i as f64 * 10.0, 10.0 + i as f64 * 5.0), v).unwrap();
    }
    s.pointer(&PointerEvent::new(PointerKind::Up, 100.0, 55.0), v).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.history.undo.len(), 1);
    assert_eq!(st.doc.spreads[0].items.len(), 1);
    assert_eq!(st.doc.spreads[0].items[0].bounds(), designcraft_geom::Rect::new(10.0, 10.0, 100.0, 55.0));
    // Move with the selection tool.
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 50.0, 30.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 70.0, 30.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 90.0, 40.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 90.0, 40.0), v).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.history.undo.len(), 2);
    assert_eq!(st.doc.spreads[0].items[0].bounds().x0, 50.0);
    // A move that ends near the margin snaps to it.
    s.pointer(&PointerEvent::new(PointerKind::Down, 60.0, 30.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 48.0, 30.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 48.0, 30.0), v).unwrap();
    // The rectangle tool's 1 pt centered stroke sits half a point outside the path.
    // The visible edge lands on the 36 pt margin.
    let it = &s.doc().unwrap().doc.spreads[0].items[0];
    assert!((it.visible_bounds().x0 - 36.0).abs() < 1e-6, "visible {:?} path {:?}", it.visible_bounds(), it.bounds());
}

/// A tool's drag while a dialog's preview is open is refused: the preview stays for the dialog to
/// keep or cancel, and the drag leaves no change without an undo step.
#[test]
fn a_tool_drag_leaves_a_dialogs_preview_alone() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let before = s.doc().unwrap().doc.clone();
    s.begin_interaction("Create Guides").unwrap();
    s.preview("layout.createGuides", json!({"rows": 2, "columns": 2})).unwrap();
    let previewed = s.doc().unwrap().doc.clone();
    assert_ne!(previewed, before, "previewed");
    s.set_tool("rectangle");
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    let err = s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap_err().to_string();
    assert!(err.contains("Create Guides is in progress"), "{err}");
    s.pointer(&PointerEvent::new(PointerKind::Drag, 250.0, 200.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 250.0, 200.0), v).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.interaction.as_ref().map(|it| it.label.as_str()), Some("Create Guides"));
    assert_eq!(st.doc, previewed, "the drag drew nothing");
    assert!(st.history.undo.is_empty());
    s.cancel_interaction();
    assert_eq!(s.doc().unwrap().doc, before, "Cancel takes the guides away");
    // With the preview gone, the next drag draws as before.
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0, 150.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 200.0, 150.0), v).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.doc.spreads[0].items.len(), 1);
    assert_eq!(st.history.undo.len(), 1);
}

/// A dialog's preview does not start while a tool's drag is open, and a drag whose release never
/// came is kept as its own undo step when the tool's next one begins.
#[test]
fn an_open_tool_drag_is_not_replaced() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    s.set_tool("rectangle");
    s.pointer(&PointerEvent::new(PointerKind::Down, 10.0, 10.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 100.0, 55.0), v).unwrap();
    let label = s.doc().unwrap().interaction.as_ref().map(|it| it.label.clone()).expect("the drag is open");
    let err = s.begin_interaction("Create Guides").unwrap_err().to_string();
    assert_eq!(err, format!("{label} is in progress"));
    assert_eq!(s.doc().unwrap().interaction.as_ref().map(|it| it.label.clone()), Some(label));
    // No release: the next press starts another drag.
    s.pointer(&PointerEvent::new(PointerKind::Down, 200.0, 200.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 300.0, 300.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 300.0, 300.0), v).unwrap();
    let st = s.doc().unwrap();
    assert!(st.interaction.is_none());
    assert_eq!(st.doc.spreads[0].items.len(), 2);
    assert_eq!(st.history.undo.len(), 2, "one undo step for each drag");
}

/// A drag left open in one document stays that document's: a finished drag in another document
/// does not take it over, and the next drag back in the first one keeps it as its own undo step.
#[test]
fn an_open_tool_drag_stays_with_its_document() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    s.execute("file.new", &json!({})).unwrap();
    s.set_active(0);
    s.set_tool("rectangle");
    s.pointer(&PointerEvent::new(PointerKind::Down, 10.0, 10.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 100.0, 55.0), v).unwrap();
    // No release: the other document's drag begins and ends.
    s.set_active(1);
    s.pointer(&PointerEvent::new(PointerKind::Down, 10.0, 10.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 100.0, 55.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 100.0, 55.0), v).unwrap();
    s.set_active(0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 200.0, 200.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 300.0, 300.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 300.0, 300.0), v).unwrap();
    let st = s.doc().unwrap();
    assert!(st.interaction.is_none());
    assert_eq!(st.doc.spreads[0].items.len(), 2);
    assert_eq!(st.history.undo.len(), 2, "one undo step for each drag");
    s.set_active(1);
    let st = s.doc().unwrap();
    assert!(st.interaction.is_none());
    assert_eq!(st.doc.spreads[0].items.len(), 1);
    assert_eq!(st.history.undo.len(), 1);
}

/// A command that runs another one (Cut runs Clear) recorded an undo step for each, so the
/// second Undo did nothing. One command is one step, whatever it runs inside.
#[test]
fn a_command_that_runs_another_is_one_undo_step() {
    let mut s = session();
    let one_step = |s: &mut Session, id: &str, p: Value, label: &str| {
        let (before, steps) = {
            let st = s.doc().unwrap();
            (st.doc.clone(), st.history.undo.len())
        };
        s.execute(id, &p).unwrap();
        let st = s.doc().unwrap();
        assert_ne!(st.doc, before, "{id} changes the document");
        assert_eq!(st.history.undo.len(), steps + 1, "{id}");
        assert_eq!(st.history.undo.last().unwrap().label, label);
        let after = st.doc.clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc, before, "one Undo takes {id} back");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc, after, "one Redo brings {id} back");
        s.execute("edit.undo", &json!({})).unwrap();
    };
    // Pasting text runs Type.
    let story = s.execute("frame.create", &json!({"rect": [36, 300, 300, 400], "content": "text", "text": "ab"})).unwrap()["story"].clone();
    s.execute("text.select", &json!({"story": story, "anchor": 2})).unwrap();
    one_step(&mut s, "edit.paste", json!({"text": "c"}), "Paste");
    let a = s.execute("frame.create", &json!({"rect": [36, 36, 136, 136]})).unwrap()["id"].clone();
    s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap();
    for (id, label) in
        [("edit.duplicate", "Duplicate"), ("object.bringToFront", "Bring to Front"), ("edit.cut", "Cut"), ("edit.pasteInPlace", "Paste in Place")]
    {
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        one_step(&mut s, id, json!({}), label);
    }
    // A script that runs Cut is three commands deep and still one step.
    let script = format!("selection.set {{\"ids\": [{a}]}}\nedit.cut {{}}");
    one_step(&mut s, "script.run", json!({"text": script}), "Run Script");
}

/// A command that fails partway strands no edits without an undo step: a script that stops at
/// a bad step rolls its earlier steps back (#709). A command that leaves its partial edit in the
/// document records an undo step for it (next test).
#[test]
fn a_command_that_fails_partway_strands_no_edits() {
    let mut s = session();
    let before = s.doc().unwrap().doc.clone();
    let script = "frame.create {\"rect\": [36, 36, 136, 136]}\nnope.command";
    assert!(s.execute("script.run", &json!({"text": script})).is_err());
    let st = s.doc().unwrap();
    assert_eq!(st.doc, before, "the first step was rolled back");
    assert!(st.history.undo.is_empty());
    assert!(s.execute("edit.undo", &json!({})).is_err(), "nothing was left to undo");
    // The next command records its step as usual.
    s.execute("frame.create", &json!({"rect": [36, 36, 136, 136]})).unwrap();
    assert_eq!(s.doc().unwrap().history.undo.len(), 1);
}

/// The same for a command that fails after a command it ran changed the document: that one leaves the
/// step to it, so it has to record one. `test.nestedFailure` is test-only scaffolding (`cmd.rs`): no
/// shipping command fails after a nested edit, now that Fill with Placeholder Text checks its target
/// before converting a frame.
#[test]
fn a_command_that_fails_after_the_one_it_ran_can_be_undone() {
    let mut s = session();
    let empty = s.execute("frame.create", &json!({"rect": [36, 36, 136, 136], "content": "unassigned"})).unwrap()["id"].clone();
    let (before, steps) = {
        let st = s.doc().unwrap();
        (st.doc.clone(), st.history.undo.len())
    };
    // It turns the empty frame into a text frame, then fails.
    assert!(s.execute("test.nestedFailure", &json!({"ids": [empty]})).is_err());
    let st = s.doc().unwrap();
    assert_ne!(st.doc, before, "the frame was converted");
    assert_eq!(st.history.undo.len(), steps + 1);
    assert_eq!(st.history.undo.last().unwrap().label, "Nested Failure");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc, before);
}

/// A script's steps still record as it runs: an Undo step takes back the step before it, not
/// what was done before the script. The script stays one step.
#[test]
fn a_script_that_undoes_its_own_step_is_one_undo_step() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 136, 136]})).unwrap();
    let script = "frame.create {\"rect\": [200, 36, 300, 136]}\nframe.create {\"rect\": [400, 36, 500, 136]}\nedit.undo {}";
    s.execute("script.run", &json!({"text": script})).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.doc.spreads[0].items.len(), 2, "the frame from before the script and the script's first");
    assert_eq!(st.history.undo.len(), 2);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 1);
}

/// A command that is no undo step itself (placing the caret) leaves the steps of the commands
/// it runs alone: turning the empty frame into a text frame can be undone.
#[test]
fn a_command_without_an_undo_step_keeps_the_steps_of_those_it_runs() {
    let mut s = session();
    let id = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("text.placeCaret", &json!({"frame": id, "point": [50, 50]})).unwrap();
    let labels: Vec<&str> = s.doc().unwrap().history.undo.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels, ["Create Frame", "Content"]);
}

#[test]
fn shift_move_does_not_take_the_other_axis() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [80.0, 100.0, 140.0, 140.0], "content": "unassigned"})).unwrap();
    // Filled, so the press inside the unselected frame picks it.
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    s.execute("guide.add", &json!({"orientation": "horizontal", "position": 102.0, "page": 0})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    let shift = designcraft_tools::Mods { shift: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 120.0).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 160.0, 121.0).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 160.0, 121.0).with_mods(shift), v).unwrap();
    let b = s.doc().unwrap().doc.spreads[0].items[0].bounds();
    assert!((b.y0 - 100.0).abs() < 1e-6, "locked axis jumped to {b:?}");
    assert!(b.x0 > 80.0);
}

#[test]
fn cmd_move_does_not_snap() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [80.0, 100.0, 140.0, 140.0], "content": "unassigned"})).unwrap();
    // Filled, so the press inside the unselected frame picks it.
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    s.execute("guide.add", &json!({"orientation": "horizontal", "position": 102.0, "page": 0})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    let cmd = designcraft_tools::Mods { cmd: true, shift: false, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, 110.0, 120.0).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 160.0, 121.0).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 160.0, 121.0).with_mods(cmd), v).unwrap();
    let b = s.doc().unwrap().doc.spreads[0].items[0].bounds();
    assert!((b.y0 - 101.0).abs() < 1e-6, "cmd move snapped to {b:?}");
    assert!(b.x0 > 80.0);
}

#[test]
fn cmd_resize_still_snaps_to_a_guide() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    // The new guide is selected: the frame created after it is the selection.
    s.execute("guide.add", &json!({"orientation": "vertical", "position": 250.0, "page": 0})).unwrap();
    s.execute("frame.create", &json!({"rect": [100.0, 100.0, 200.0, 180.0], "content": "unassigned"})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    let b0 = s.doc().unwrap().doc.spreads[0].items[0].bounds();
    let right = s.layout().to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(b0.x1, b0.center().y));
    let cmd = designcraft_tools::Mods { cmd: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, right.x, right.y).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, right.x + 47.0, right.y).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, right.x + 47.0, right.y).with_mods(cmd), v).unwrap();
    let it = &s.doc().unwrap().doc.spreads[0].items[0];
    let b = it.bounds();
    assert!((b.x1 - 250.0).abs() < 1e-6, "cmd resize did not snap the moving edge: {b:?}");
    assert!((b.x0 - b0.x0).abs() < 1e-6 && (b.y0 - b0.y0).abs() < 1e-6 && (b.y1 - b0.y1).abs() < 1e-6, "{b:?}");
    let expect = (b.x1 - b.x0).abs() / b0.width() * (b.y1 - b.y0).abs() / b0.height();
    assert!((it.stroke.weight - expect.sqrt()).abs() < 1e-6, "content scale weight {} want {}", it.stroke.weight, expect.sqrt());
}

#[test]
fn shift_move_on_a_turned_spread_stays_on_the_line() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [80.0, 100.0, 140.0, 140.0], "content": "unassigned"})).unwrap();
    // Filled, so the press inside the unselected frame picks it.
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    s.execute("layout.rotateSpreadView", &json!({"angle": 90})).unwrap();
    // Vertical guide sits on the spread axis that a screen-horizontal Shift lock must not offer.
    s.execute("guide.add", &json!({"orientation": "vertical", "position": 82.0, "page": 0})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    let b0 = s.doc().unwrap().doc.spreads[0].items[0].bounds();
    let c = s.layout().to_canvas(designcraft_doc::SpreadRef::Doc(0), b0.center());
    let shift = designcraft_tools::Mods { shift: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, c.x, c.y).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, c.x + 60.0, c.y + 1.0).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, c.x + 60.0, c.y + 1.0).with_mods(shift), v).unwrap();
    let b = s.doc().unwrap().doc.spreads[0].items[0].bounds();
    assert!((b.x0 - b0.x0).abs() < 1e-6, "locked screen axis jumped to {b:?}");
    assert!((b.y0 - b0.y0).abs() > 1.0, "free axis did not move: {b:?}");
}

#[test]
fn pages_and_layers() {
    let mut s = session();
    s.execute("layout.pages.insert", &json!({"count": 3})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_count(), 5);
    s.execute("layout.pages.delete", &json!({"pages": [0]})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_count(), 4);
    s.execute("layer.new", &json!({"name": "Text"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.layers[0].name, "Text");
}

#[test]
fn sample_document_is_valid_and_composes() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let st = s.doc().unwrap();
    st.doc.check().unwrap();
    assert_eq!(st.doc.page_count(), 4);
    let i = s.execute("document.inspect", &json!({})).unwrap();
    assert!(i["stories"].as_array().unwrap().len() >= 8);
    // Save/load round trip.
    let bytes = cmd::file_bytes(&s.doc().unwrap().doc).unwrap();
    let back = cmd::file_from(&bytes).unwrap();
    assert_eq!(back.page_count(), 4);
    assert_eq!(back.assets.len(), s.doc().unwrap().doc.assets.len());
    assert!(back.assets.values().all(|a| !a.data.is_empty()));
}

#[test]
fn every_command_has_metadata() {
    let mut ids = std::collections::HashSet::new();
    for c in command_specs() {
        assert!(ids.insert(c.id), "duplicate command {}", c.id);
        assert!(!c.label.is_empty() && !c.params.is_empty(), "{}", c.id);
    }
    assert!(command_specs().len() > 60);
}

#[test]
fn align_and_distribute() {
    let mut s = session();
    let mut ids = vec![];
    for (x, w) in [(10.0, 20.0), (100.0, 40.0), (300.0, 10.0)] {
        let r = s.execute("frame.create", &json!({"rect": [x, 50.0 + x / 10.0, x + w, 100.0], "content": "unassigned"})).unwrap();
        ids.push(r["id"].as_u64().unwrap());
    }
    s.execute("object.align", &json!({"ids": ids, "edge": "top"})).unwrap();
    let st = s.doc().unwrap();
    let tops: Vec<f64> = ids.iter().map(|i| st.doc.item(designcraft_doc::ItemId(*i)).unwrap().bounds().y0).collect();
    assert!(tops.iter().all(|t| (*t - 51.0).abs() < 1e-9), "{tops:?}");
    s.execute("object.distribute", &json!({"ids": ids, "by": "spacing"})).unwrap();
    let st = s.doc().unwrap();
    let b: Vec<designcraft_geom::Rect> = ids.iter().map(|i| st.doc.item(designcraft_doc::ItemId(*i)).unwrap().bounds()).collect();
    assert!(((b[1].x0 - b[0].x1) - (b[2].x0 - b[1].x1)).abs() < 1e-9);
    s.execute("object.align", &json!({"ids": [ids[0]], "edge": "left", "to": "margins"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(ids[0])).unwrap().bounds().x0, 36.0);
}

#[test]
fn pen_draws_and_direct_selection_edits() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    s.set_tool("pen");
    let click = |s: &mut Session, x: f64, y: f64| {
        s.pointer(&PointerEvent::new(PointerKind::Down, x, y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, x, y), v).unwrap();
    };
    click(&mut s, 100.0, 100.0);
    click(&mut s, 200.0, 100.0);
    // A smooth point (drag).
    s.pointer(&PointerEvent::new(PointerKind::Down, 200.0, 200.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 240.0, 200.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 240.0, 200.0), v).unwrap();
    click(&mut s, 100.0, 100.0); // close
    let st = s.doc().unwrap();
    let it = &st.doc.spreads[0].items[0];
    assert_eq!(it.path.subpaths[0].anchors.len(), 3);
    assert!(it.path.subpaths[0].closed);
    assert!(it.path.subpaths[0].anchors[2].has_out());
    let id = it.id;
    // Direct Selection: drag the first anchor.
    s.set_tool("directSelection");
    s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 90.0, 80.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 90.0, 80.0), v).unwrap();
    let a = s.doc().unwrap().doc.item(id).unwrap().path.subpaths[0].anchors[0].p;
    // The pen placed this anchor on the baseline at y 96. Dragging toward (90, 80)
    // proposes y 76, and the baseline at 72 is inside the zone, so the anchor lands at (90, 72).
    assert_eq!(a, designcraft_geom::Point::new(90.0, 72.0));
}

/// #4276: closing a path leaves it selected, yet the pen must immediately start a second path;
/// the same holds when any other object (including an open path) is already selected.
#[test]
fn pen_draws_a_second_path_after_closing_and_with_existing_selection() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    s.set_tool("pen");
    let click = |s: &mut Session, x: f64, y: f64| {
        s.pointer(&PointerEvent::new(PointerKind::Down, x, y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, x, y), v).unwrap();
    };

    // First closed path (stays selected after closing).
    click(&mut s, 80.0, 80.0);
    click(&mut s, 160.0, 80.0);
    click(&mut s, 120.0, 150.0);
    click(&mut s, 80.0, 80.0);
    let first_id = s.doc().unwrap().doc.spreads[0].items[0].id;
    let first_path = s.doc().unwrap().doc.item(first_id).unwrap().path.clone();
    assert_eq!(s.doc().unwrap().selection.items, vec![first_id]);
    assert!(first_path.subpaths[0].closed);

    // Immediately draw a second closed path without deselecting (including a dragged smooth 2nd point).
    click(&mut s, 260.0, 80.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 360.0, 80.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 390.0, 110.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 390.0, 110.0), v).unwrap();
    click(&mut s, 310.0, 170.0);
    click(&mut s, 260.0, 80.0);
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 2, "second closed path created");
    let second = &s.doc().unwrap().doc.spreads[0].items[1];
    assert_ne!(second.id, first_id);
    assert!(second.path.subpaths[0].closed);
    assert_eq!(second.path.subpaths[0].anchors.len(), 3);
    assert_eq!(s.doc().unwrap().doc.item(first_id).unwrap().path, first_path, "first path untouched");

    // With an open path selected, clicking elsewhere starts a new path instead of mutating it.
    let open_id = designcraft_doc::ItemId(
        s.execute("path.create", &json!({"anchors": [{"p": [80, 260]}, {"p": [160, 260]}]})).unwrap()["id"].as_u64().unwrap(),
    );
    let open_path = s.doc().unwrap().doc.item(open_id).unwrap().path.clone();
    assert_eq!(s.doc().unwrap().selection.items, vec![open_id]);
    click(&mut s, 260.0, 260.0);
    click(&mut s, 360.0, 260.0);
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 4, "new path created alongside selected open path");
    assert_eq!(s.doc().unwrap().doc.item(open_id).unwrap().path, open_path, "selected open path untouched");
}

/// Direct Selection shows a selected object's text wrap outline points and drags them; the pen
/// adds points on that outline. The object's own path stays as it was.
#[test]
fn direct_selection_and_pen_edit_a_text_wrap_outline() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let id = designcraft_doc::ItemId(
        s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap(),
    );
    s.execute("object.textWrap", &json!({"ids": [id.0], "mode": "boundingBox", "offset": 20})).unwrap();
    let frame_path = s.doc().unwrap().doc.item(id).unwrap().path.clone();
    let wrap = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().wrap.path.clone();
    s.set_tool("directSelection");
    s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    // The outline's top-left point, 20 pt out from the frame's corner.
    s.pointer(&PointerEvent::new(PointerKind::Down, 80.0, 80.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 50.0, 80.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 50.0, 80.0), v).unwrap();
    let b = wrap(&s).expect("a user-modified outline").bounds().unwrap();
    assert!(b.x0 < 70.0, "{b:?}");
    assert_eq!(s.doc().unwrap().doc.item(id).unwrap().path, frame_path);
    assert_eq!(s.doc().unwrap().selection.wrap_anchors.len(), 1, "the dragged point is selected");
    // The pen on the outline's bottom edge adds a point there.
    let n = wrap(&s).unwrap().anchor_count();
    s.set_tool("pen");
    s.pointer(&PointerEvent::new(PointerKind::Down, 150.0, 220.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 150.0, 220.0), v).unwrap();
    assert_eq!(wrap(&s).unwrap().anchor_count(), n + 1);
    assert_eq!(s.doc().unwrap().doc.item(id).unwrap().path, frame_path);
}

#[test]
fn rotate_scale_shear_and_eyedropper() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 150], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [300, 100, 340, 140], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("transform.rotate", &json!({"ids": [a], "angle": 90})).unwrap();
    let r = s.doc().unwrap().doc.item(designcraft_doc::ItemId(a)).unwrap().bounds();
    assert!((r.width() - 50.0).abs() < 1e-6 && (r.height() - 100.0).abs() < 1e-6, "{r:?}");
    s.execute("transform.scale", &json!({"ids": [b], "sx": 2.0})).unwrap();
    let r = s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().bounds();
    assert!((r.width() - 80.0).abs() < 1e-6, "{r:?}");
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    s.execute("object.matchAttributes", &json!({"from": a})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().fill.swatch, "C=100 M=0 Y=0 K=0");
    s.execute("transform.shear", &json!({"ids": [b], "angle": 20})).unwrap();
}

#[test]
fn place_gun_click_drag_and_into_frame() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let b64 = cmd::base64_encode(&png);
    s.execute("place.load", &json!({"base64": b64, "name": "a.png"})).unwrap();
    assert_eq!(s.tool_id(), "placeGun");
    let v = ViewInfo::at_zoom(1.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 180.0, 300.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 180.0, 300.0), v).unwrap();
    let st = s.doc().unwrap();
    let it = st.doc.spreads[0].items.last().unwrap();
    // Dragged 80×200 → fit proportionally: 80×40.
    assert_eq!(it.bounds(), designcraft_geom::Rect::new(100.0, 100.0, 180.0, 140.0));
    assert_eq!(s.tool_id(), "selection");
    // Into an empty frame.
    let f = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.execute("place.load", &json!({"base64": b64})).unwrap();
    s.execute("place.drop", &json!({"frame": f})).unwrap();
    let graphic_xf = |s: &Session| match &s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().content {
        designcraft_doc::Content::Graphic(g) => g.xf,
        _ => panic!("not a graphic"),
    };
    let placed = graphic_xf(&s);
    // Dragging the top edge down crops the top only: the image stays where it is.
    s.execute("selection.set", &json!({"ids": [f]})).unwrap();
    s.execute("transform.resize", &json!({"from": [300, 300, 400, 400], "to": [300, 340, 400, 400]})).unwrap();
    assert_eq!(graphic_xf(&s), placed);
}

/// A place-cursor drag draws the frame at the graphic's proportions from where it started, as
/// InDesign does, shows its scale, and places exactly that frame, in any direction.
#[test]
fn place_gun_drag_previews_and_places_a_proportional_frame() {
    use designcraft_tools::{Cursor, Mods, Overlay, PointerEvent, PointerKind};
    let mut s = session();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    s.execute("place.load", &json!({"base64": cmd::base64_encode(&png), "name": "a.png"})).unwrap();
    let v = ViewInfo::at_zoom(1.0);
    let p = designcraft_geom::Point::new;
    assert_eq!(s.cursor(p(300.0, 300.0), Mods::default(), v), Cursor::LoadedGraphic);
    // Up and to the left: 80 × 200 holds the 40 × 20 graphic at 200 %, 80 × 40, hanging from the press.
    s.pointer(&PointerEvent::new(PointerKind::Down, 300.0, 300.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 220.0, 100.0), v).unwrap();
    assert_eq!(s.cursor(p(220.0, 100.0), Mods::default(), v), Cursor::Crosshair, "the crosshair while drawing");
    let o = s.overlays(v);
    assert!(o.iter().any(|o| matches!(o, Overlay::Marquee(r) if *r == designcraft_geom::Rect::new(220.0, 260.0, 300.0, 300.0))), "{o:?}");
    assert!(
        o.iter().any(|o| matches!(o, Overlay::Measure { text, .. } if text == "X: 200.00%
Y: 200.00%")),
        "{o:?}"
    );
    s.pointer(&PointerEvent::new(PointerKind::Up, 220.0, 100.0), v).unwrap();
    let it = s.doc().unwrap().doc.spreads[0].items.last().unwrap().clone();
    assert_eq!(it.bounds(), designcraft_geom::Rect::new(220.0, 260.0, 300.0, 300.0), "the frame previewed");
    // 80 × 1 is past the drag tolerance, but its 2 × 1 proportional frame is too small for
    // `place.drop`, which places at natural size: the preview shows that frame and 100 %.
    s.execute("place.load", &json!({"base64": cmd::base64_encode(&png), "name": "a.png"})).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 400.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 180.0, 401.0), v).unwrap();
    let natural = designcraft_geom::Rect::new(100.0, 400.0, 140.0, 420.0);
    let o = s.overlays(v);
    assert!(o.iter().any(|o| matches!(o, Overlay::Marquee(r) if *r == natural)), "{o:?}");
    assert!(
        o.iter().any(|o| matches!(o, Overlay::Measure { text, .. } if text == "X: 100.00%
Y: 100.00%")),
        "{o:?}"
    );
    s.pointer(&PointerEvent::new(PointerKind::Up, 180.0, 401.0), v).unwrap();
    let it = s.doc().unwrap().doc.spreads[0].items.last().unwrap().clone();
    assert_eq!(it.bounds(), natural, "the frame previewed");
    // A drag under the threshold is a click: no frame drawn, the graphic at actual size where
    // the press was.
    s.execute("place.load", &json!({"base64": cmd::base64_encode(&png), "name": "a.png"})).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 500.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 102.5, 501.25), v).unwrap();
    assert!(!s.overlays(v).iter().any(|o| matches!(o, Overlay::Marquee(_))), "no frame yet");
    assert_eq!(s.cursor(p(102.5, 501.25), Mods::default(), v), Cursor::LoadedGraphic, "the thumbnail stays");
    s.pointer(&PointerEvent::new(PointerKind::Up, 102.5, 501.25), v).unwrap();
    let it = s.doc().unwrap().doc.spreads[0].items.last().unwrap().clone();
    assert_eq!(it.bounds(), designcraft_geom::Rect::new(100.0, 500.0, 140.0, 520.0), "actual size at the press");
    // With no graphic loaded there's no thumbnail to show: the crosshair, before any press too.
    s.loaded = None;
    s.set_tool("placeGun");
    assert_eq!(s.cursor(p(300.0, 300.0), Mods::default(), v), Cursor::Crosshair);
}

#[test]
fn preflight_reports_overset_and_missing_fonts() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 100, 50], "content": "text", "text": "This text will not fit in such a tiny frame at all."}))
        .unwrap();
    s.execute("text.select", &json!({"story": s.doc().unwrap().doc.stories.keys().next().unwrap().0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("type.char", &json!({"attrs": {"fontFamily": "Nonexistent Sans"}})).unwrap();
    let r = s.execute("preflight.run", &json!({})).unwrap();
    let kinds: Vec<&str> = r["issues"].as_array().unwrap().iter().map(|i| i["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"overset") && kinds.contains(&"missingFont"), "{kinds:?}");
    assert_eq!(r["errors"], 2);
}

#[test]
fn hyperlinks_and_bookmarks_reach_the_pdf() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    s.execute("selection.set", &json!({"ids": [39]})).unwrap();
    s.execute("hyperlink.create", &json!({"url": "https://example.com/designcraft"})).unwrap();
    let d = s.execute("document.inspect", &json!({})).unwrap();
    let sid = d["stories"][0]["id"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 3})).unwrap();
    s.execute("hyperlink.create", &json!({"page": 3})).unwrap();
    s.execute("bookmark.add", &json!({"name": "Cover", "page": 1})).unwrap();
    s.execute("bookmark.add", &json!({"name": "Feature", "page": 2})).unwrap();
    assert_eq!(s.execute("hyperlink.list", &json!({})).unwrap().as_array().unwrap().len(), 2);
    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let bytes = cmd::base64_decode(r["base64"].as_str().unwrap());
    let pdf = hayro_syntax::Pdf::new(bytes).expect("valid pdf");
    assert_eq!(pdf.pages().len(), 4);
    // Round trip through the native format keeps them.
    let back = cmd::file_from(&cmd::file_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
    assert_eq!(back.hyperlinks.len(), 2);
    assert_eq!(back.bookmarks.len(), 2);
}

#[test]
fn serialized_document_opens_again() {
    // The web app saves (downloads) what `file.serialize` returns: it must be the file's exact bytes.
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Saved on the web"})).unwrap();
    let r = s.execute("file.serialize", &json!({})).unwrap();
    let bytes = cmd::base64_decode(r["base64"].as_str().expect("base64"));
    assert_eq!(bytes, cmd::to_bytes(&s.doc().unwrap().doc).unwrap());
    s.execute("file.openBytes", &json!({"name": "copy", "base64": r["base64"]})).unwrap();
    let d = s.execute("document.inspect", &json!({})).unwrap();
    assert_eq!(d["stories"][0]["preview"], "Saved on the web");
}

#[test]
fn active_layer_survives_undoing_new_layer() {
    let mut s = session();
    let layer_of = |s: &mut Session, id: u64| {
        let d = s.execute("document.inspect", &json!({})).unwrap();
        let items = d["spreads"].as_array().unwrap().iter().flat_map(|sp| sp["items"].as_array().unwrap().clone()).collect::<Vec<_>>();
        let it = items.into_iter().find(|i| i["id"] == id).unwrap();
        let layers: Vec<Value> = d["layers"].as_array().unwrap().iter().map(|l| l["id"].clone()).collect();
        (it["layer"].clone(), layers)
    };
    // New Layer, then Undo: the new layer is gone, so it can't stay the active one.
    s.execute("layer.new", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Visible"})).unwrap();
    let (layer, layers) = layer_of(&mut s, f["id"].as_u64().unwrap());
    assert!(layers.contains(&layer), "frame on layer {layer} not in {layers:?}");
    // Delete Unused Layers removing the (empty) active layer.
    s.execute("layer.new", &json!({})).unwrap();
    s.execute("layer.deleteUnused", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [36, 236, 300, 400], "content": "text", "text": "Also visible"})).unwrap();
    let (layer, layers) = layer_of(&mut s, f["id"].as_u64().unwrap());
    assert!(layers.contains(&layer), "frame on layer {layer} not in {layers:?}");
}

#[test]
fn step_and_repeat_grid() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 66, 66], "content": "unassigned"})).unwrap();
    let r = s.execute("edit.stepAndRepeat", &json!({"rows": 3, "columns": 4, "dx": 40, "dy": 40})).unwrap();
    assert_eq!(r["created"], 11);
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 12);
    let last = s.doc().unwrap().doc.spreads[0].items.last().unwrap().bounds();
    assert_eq!(last.x0, 36.0 + 3.0 * 40.0);
    assert_eq!(last.y0, 36.0 + 2.0 * 40.0);
}

/// rows × columns once overflowed: a panic in debug builds, and in release builds a product that
/// wrapped to 0 passed the 1000-copy limit and started a grid of 2⁶⁴ copies.
#[test]
fn step_and_repeat_with_a_huge_grid_makes_no_grid() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 66, 66], "content": "unassigned"})).unwrap();
    let items = |s: &Session| s.doc().unwrap().doc.spreads[0].items.len();
    let before = items(&s);
    // Counts past the limit are an error, and nothing is copied.
    assert!(s.execute("edit.stepAndRepeat", &json!({"rows": 4_294_967_296_u64, "columns": 4_294_967_296_u64})).is_err());
    assert_eq!(items(&s), before);
}

/// The column count is the caller's and sizes a list every time the page's columns are laid out.
#[test]
fn new_document_caps_the_column_count() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"columns": 4_000_000_000_u64})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].pages[0].columns.count, 216);
    // Past u32 the count wrapped (2³² + 3 became 3).
    s.execute("file.new", &json!({"columns": 4_294_967_299_u64})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].pages[0].columns.count, 216);
}

#[test]
fn snippets_roundtrip_between_documents() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    s.execute("selection.set", &json!({"ids": [39]})).unwrap();
    let snip = s.execute("snippet.export", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("snippet.place", &json!({"base64": snip["base64"], "x": 36.0, "y": 36.0})).unwrap();
    let id = designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap());
    let st = s.doc().unwrap();
    let it = st.doc.item(id).unwrap();
    assert_eq!(it.bounds().x0, 36.0);
    let sid = it.text_frame().unwrap().story;
    assert!(st.doc.story(sid).unwrap().text.starts_with("Every page begins"));
    assert!(st.doc.styles.para("Body").is_some());
    st.doc.check().unwrap();
}

#[test]
fn object_styles_create_and_apply() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [36, 36, 136, 136], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "C=0 M=100 Y=0 K=0"})).unwrap();
    s.execute("object.stroke", &json!({"weight": 4.0})).unwrap();
    s.execute("style.object.create", &json!({"name": "Magenta Box"})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200, 36, 300, 136], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("style.object.apply", &json!({"name": "Magenta Box"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let (ia, ib) = (d.item(designcraft_doc::ItemId(a)).unwrap(), d.item(designcraft_doc::ItemId(b)).unwrap());
    assert_eq!(ia.fill, ib.fill);
    assert_eq!(ib.stroke.weight, 4.0);
    assert_eq!(ib.object_style, "Magenta Box");
}

#[test]
fn deleting_an_object_style_moves_every_reference_to_the_replacement() {
    use designcraft_doc::{BASIC_GRAPHICS_FRAME, ItemId, NO_OBJECT_STYLE};
    let mut s = session();
    let frame = |s: &mut Session, x: f64| {
        s.execute("frame.create", &json!({"rect": [x, 36, x + 100.0, 136], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap()
    };
    let a = frame(&mut s, 36.0);
    s.execute("object.stroke", &json!({"weight": 4.0, "ids": [a]})).unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    s.execute("style.object.create", &json!({"name": "Heavy"})).unwrap();
    s.execute("style.object.duplicate", &json!({"name": "Heavy"})).unwrap();
    let d = &s.doc().unwrap().doc.styles;
    let (heavy, copy) = (d.object_style("Heavy").unwrap().clone(), d.object_style("Heavy copy").unwrap().clone());
    assert_eq!(heavy.stroke, copy.stroke);
    assert_eq!(heavy.fill, copy.fill);

    s.execute("style.object.create", &json!({"name": "Child", "fromSelection": false})).unwrap();
    s.edit(|d, _| {
        d.styles_mut().object.iter_mut().find(|o| o.name == "Child").unwrap().based_on = Some("Heavy copy".into());
        d.styles_mut().object.iter_mut().find(|o| o.name == "Heavy copy").unwrap().based_on = Some(BASIC_GRAPHICS_FRAME.into());
        d.styles_mut().default_graphic_frame = "Heavy copy".into();
        Ok(())
    })
    .unwrap();
    let b = frame(&mut s, 200.0);
    s.execute("style.object.apply", &json!({"name": "Heavy copy", "ids": [b]})).unwrap();

    assert!(s.execute("style.object.delete", &json!({"name": NO_OBJECT_STYLE})).is_err());
    assert!(s.execute("style.object.delete", &json!({"name": BASIC_GRAPHICS_FRAME})).is_err());
    assert!(s.execute("style.object.delete", &json!({"name": "Nope"})).is_err());
    let r = s.execute("style.object.delete", &json!({"name": "Heavy copy", "replaceWith": "Heavy"})).unwrap();
    assert_eq!(r["restyled"], 1);
    let d = &s.doc().unwrap().doc;
    assert!(d.styles.object_style("Heavy copy").is_none());
    assert_eq!(d.item(ItemId(b)).unwrap().object_style, "Heavy");
    assert_eq!(d.item(ItemId(b)).unwrap().stroke.weight, 4.0);
    assert_eq!(d.styles.object_style("Child").unwrap().based_on.as_deref(), Some(BASIC_GRAPHICS_FRAME));
    assert_eq!(d.styles.default_graphic_frame, "Heavy");

    // [None] keeps the look and drops the style.
    s.execute("style.object.delete", &json!({"name": "Heavy"})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.item(ItemId(b)).unwrap().object_style, NO_OBJECT_STYLE);
    assert_eq!(d.item(ItemId(b)).unwrap().stroke.weight, 4.0);
    assert_eq!(d.styles.default_graphic_frame, BASIC_GRAPHICS_FRAME);
    assert!(d.styles.object.iter().all(|o| o.name != "Heavy"));

    // A custom name in brackets is not a built-in: it duplicates under its own name and deletes.
    s.execute("style.object.create", &json!({"name": "[Draft] Frame", "fromSelection": false})).unwrap();
    let r = s.execute("style.object.duplicate", &json!({"name": "[Draft] Frame"})).unwrap();
    assert_eq!(r["name"], "[Draft] Frame copy");
    s.execute("style.object.duplicate", &json!({"name": "[Draft] Frame", "to": "[Draft] Other"})).unwrap();
    assert!(s.execute("style.object.duplicate", &json!({"name": "[Draft] Frame", "to": BASIC_GRAPHICS_FRAME})).is_err());
    s.execute("style.object.delete", &json!({"name": "[Draft] Frame"})).unwrap();
    assert!(s.doc().unwrap().doc.styles.object_style("[Draft] Frame").is_none());
    assert!(s.execute("style.object.delete", &json!({"name": BASIC_GRAPHICS_FRAME})).is_err());
}

#[test]
fn object_style_effects_follow_the_style_until_overridden() {
    use designcraft_doc::{BASIC_GRAPHICS_FRAME, ItemId};
    let mut s = session();
    let frame = |s: &mut Session, x: f64| {
        let r = s.execute("frame.create", &json!({"rect": [x, 36, x + 100.0, 136], "content": "unassigned"})).unwrap();
        r["id"].as_u64().unwrap()
    };
    let item = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().clone();
    let shadow = |s: &Session, id: u64| item(s, id).effects.drop_shadow;
    let a = frame(&mut s, 36.0);
    s.execute("object.dropShadow", &json!({"on": true, "distance": 0, "size": 12, "opacity": 0.28, "ids": [a]})).unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    s.execute("style.object.create", &json!({"name": "Photo", "fromSelection": true})).unwrap();
    let b = frame(&mut s, 200.0);
    let c = frame(&mut s, 360.0);
    s.execute("style.object.apply", &json!({"name": "Photo", "ids": [a, b, c]})).unwrap();
    assert_eq!(shadow(&s, b), shadow(&s, a));
    assert!(shadow(&s, b).on && shadow(&s, b).size == 12.0);
    s.execute("object.dropShadow", &json!({"on": true, "size": 30, "ids": [c]})).unwrap();

    // Editing the style updates the items that follow it; `c`'s local shadow stays.
    let r = s.execute("style.object.edit", &json!({"name": "Photo", "dropShadow": {"size": 20}})).unwrap();
    assert_eq!(r["updated"], 2);
    assert_eq!((shadow(&s, a).size, shadow(&s, b).size, shadow(&s, c).size), (20.0, 20.0, 30.0));
    assert_eq!(shadow(&s, a).opacity, 0.28);
    s.execute("style.object.clearOverrides", &json!({"ids": [c]})).unwrap();
    assert_eq!(shadow(&s, c), shadow(&s, a));

    // Saved and opened again, the style keeps its effects.
    let bytes = s.execute("file.serialize", &json!({})).unwrap();
    let mut back = Session::new();
    back.execute("file.openBytes", &json!({"name": "copy", "base64": bytes["base64"]})).unwrap();
    let d = &back.doc().unwrap().doc;
    assert_eq!(d.styles.object_style("Photo").unwrap().effects.as_ref().unwrap().drop_shadow.size, 20.0);
    assert!(d.styles.object_style(BASIC_GRAPHICS_FRAME).unwrap().effects.is_none());

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shadow(&s, c).size, 30.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((shadow(&s, a).size, shadow(&s, b).size), (12.0, 12.0));
    assert_eq!(s.doc().unwrap().doc.styles.object_style("Photo").unwrap().effects.as_ref().unwrap().drop_shadow.size, 12.0);

    // A style that didn't set effects gives them to the items using it that have no effects of
    // their own, and to new frames that get it by default; `null` stops setting them.
    let e = frame(&mut s, 36.0);
    let f = frame(&mut s, 200.0);
    s.execute("style.object.apply", &json!({"name": BASIC_GRAPHICS_FRAME, "ids": [e, f]})).unwrap();
    s.execute("object.dropShadow", &json!({"on": true, "ids": [e]})).unwrap();
    let r = s.execute("style.object.edit", &json!({"name": BASIC_GRAPHICS_FRAME, "feather": 4})).unwrap();
    assert_eq!(r["updated"], 1);
    assert!(item(&s, e).effects.drop_shadow.on && item(&s, e).effects.feather == 0.0);
    assert_eq!(item(&s, f).effects, designcraft_doc::Effects { feather: 4.0, ..Default::default() });
    let g = s.execute("frame.create", &json!({"rect": [36, 300, 136, 400], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!((item(&s, g).object_style.as_str(), item(&s, g).effects.feather), (BASIC_GRAPHICS_FRAME, 4.0));
    s.execute("style.object.edit", &json!({"name": BASIC_GRAPHICS_FRAME, "effects": null})).unwrap();
    assert!(s.doc().unwrap().doc.styles.object_style(BASIC_GRAPHICS_FRAME).unwrap().effects.is_none());
    assert_eq!(item(&s, f).effects.feather, 4.0);

    // Nothing to change: no edit, no undo step.
    let rev = s.doc().unwrap().revision;
    s.execute("style.object.edit", &json!({"name": BASIC_GRAPHICS_FRAME, "effects": null})).unwrap();
    s.execute("style.object.clearOverrides", &json!({"ids": [a, b]})).unwrap();
    assert_eq!(s.doc().unwrap().revision, rev);
}

/// `style.object.create` and `edit` refuse an unknown swatch, a misspelled setting (a stroke type's
/// included), a word or null for a switch, a rename that isn't a name, a corner size outside
/// 0–10000 pt, a stroke gap tint outside 0–1, and a stroke type `object.stroke` refuses (a dash
/// pattern of zeros or of 65 lengths, stripes that are empty, too many or past the weight, an
/// unknown stroke style).
#[test]
fn object_style_parameters_are_checked() {
    let mut s = session();
    s.execute("style.object.create", &json!({"name": "Framed", "fromSelection": false})).unwrap();
    for bad in [
        json!({"fill": "Nope"}),
        json!({"fill": {"swatch": "Nope"}}),
        json!({"stroke": {"swatch": "Nope"}}),
        json!({"stroke": {"wieght": 5}}),
        json!({"fill": {"tnt": 0.5}}),
        json!({"corners": {"shpae": "rounded"}}),
        json!({"corners": {"size": -1}}),
        json!({"corners": {"size": 10_001}}),
        json!({"applyNextStyle": null}),
        json!({"stroke": {"gapTint": -1}}),
        json!({"stroke": {"gapTint": 1.5}}),
        json!({"stroke": {"type": {"kind": "dashed", "pattern": [2, 2], "patern": [4, 4]}}}),
        json!({"stroke": {"type": {"kind": "solid", "pattern": [2, 2]}}}),
        json!({"stroke": {"type": {"bands": [[0, 0.5]]}}}),
        json!({"stroke": {"type": {"kind": "dashed", "pattern": [0, 0]}}}),
        json!({"stroke": {"type": {"kind": "dashed", "pattern": vec![4; 65]}}}),
        json!({"stroke": {"type": {"kind": "stripes", "bands": []}}}),
        json!({"stroke": {"type": {"kind": "stripes", "bands": [[0.5, 0.7]]}}}),
        json!({"stroke": {"type": {"kind": "stripes", "bands": vec![[0.0, 0.01]; 65]}}}),
        json!({"stroke": {"type": {"kind": "style", "name": "Nope"}}}),
    ] {
        let mut p = bad.clone();
        p["name"] = json!("Framed");
        assert!(s.execute("style.object.edit", &p).is_err(), "{bad}");
        p["name"] = json!("Other");
        assert!(s.execute("style.object.create", &p).is_err(), "{bad}");
    }
    let c = json!({"shape": "rounded", "size": -1});
    assert!(s.execute("style.object.create", &json!({"name": "Odd", "corners": {"corners": [c, c, c, c]}})).is_err());
    for from in [json!("yes"), json!(null)] {
        assert!(s.execute("style.object.create", &json!({"name": "Other", "fromSelection": from})).is_err(), "{from}");
    }
    for rename in [json!(3), json!(null), json!(true)] {
        assert!(s.execute("style.object.edit", &json!({"name": "Framed", "rename": rename})).is_err(), "{rename}");
    }
    let names: Vec<_> = s.doc().unwrap().doc.styles.object.iter().map(|o| o.name.clone()).collect();
    assert!(!names.iter().any(|n| n == "Other" || n == "Odd"), "{names:?}");
    // A stroke type the style already has is kept, even when its stroke style was deleted since.
    s.execute("strokeStyle.new", &json!({"name": "Rails", "type": "stripes", "bands": [[0, 0.3], [0.7, 0.3]]})).unwrap();
    let rails = json!({"kind": "style", "name": "Rails"});
    s.execute("style.object.edit", &json!({"name": "Framed", "stroke": {"type": rails}})).unwrap();
    s.execute("strokeStyle.delete", &json!({"name": "Rails"})).unwrap();
    s.execute("style.object.edit", &json!({"name": "Framed", "stroke": {"type": rails, "weight": 3}})).unwrap();
}

/// An edit that leaves the style as it is answers with the same fields as one that changes it.
#[test]
fn an_object_style_edit_that_changes_nothing_reports_no_restyled_frames() {
    let mut s = session();
    s.execute("style.object.create", &json!({"name": "Framed", "fromSelection": false})).unwrap();
    let r = s.execute("style.object.edit", &json!({"name": "Framed"})).unwrap();
    assert_eq!((r["name"].as_str(), r["updated"].as_u64(), r["restyled"].as_u64()), (Some("Framed"), Some(0), Some(0)), "{r}");
}

/// The course's "Rounded Corner Image, White Stroke" style: made from a frame with rounded corners
/// and a paper stroke, applied to another frame, then edited (a thicker stroke, bigger corners):
/// the frames that follow the style change, one with its own stroke keeps it; a rename follows.
#[test]
fn object_styles_carry_corners_and_their_stroke_and_corners_can_be_edited() {
    use designcraft_doc::ItemId;
    use designcraft_geom::corners::CornerShape;
    let mut s = session();
    let frame = |s: &mut Session, x: f64| {
        s.execute("frame.create", &json!({"rect": [x, 36, x + 100.0, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap()
    };
    let item = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().clone();
    let a = frame(&mut s, 36.0);
    s.execute("object.cornerOptions", &json!({"shape": "rounded", "size": 18, "ids": [a]})).unwrap();
    s.execute("object.stroke", &json!({"swatch": "[Paper]", "weight": 2.5, "ids": [a]})).unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    let name =
        s.execute("style.object.create", &json!({"name": "Rounded Corner Image, White Stroke"})).unwrap()["name"].as_str().unwrap().to_string();
    let os = s.doc().unwrap().doc.styles.object_style(&name).cloned().unwrap();
    assert_eq!(os.corners.unwrap().corners[0].shape, CornerShape::Rounded);
    let (b, c) = (frame(&mut s, 200.0), frame(&mut s, 360.0));
    s.execute("style.object.apply", &json!({"name": name, "ids": [a, b, c]})).unwrap();
    assert_eq!((item(&s, b).corners, item(&s, b).stroke.weight, item(&s, b).stroke.swatch.as_str()), (item(&s, a).corners, 2.5, "[Paper]"));
    s.execute("object.stroke", &json!({"weight": 1, "ids": [c]})).unwrap();

    let r = s.execute("style.object.edit", &json!({"name": name, "stroke": {"weight": 6}, "corners": {"size": 30}})).unwrap();
    assert_eq!(r["updated"], 3);
    assert_eq!((item(&s, a).stroke.weight, item(&s, b).stroke.weight, item(&s, c).stroke.weight), (6.0, 6.0, 1.0));
    assert_eq!(item(&s, b).stroke.swatch, "[Paper]");
    assert!(item(&s, c).corners.corners.iter().all(|k| k.shape == CornerShape::Rounded && k.size == 30.0), "corners follow apart from the stroke");
    s.execute("style.object.edit", &json!({"name": name, "fill": "[Black]"})).unwrap();
    assert_eq!(item(&s, b).fill.swatch, "[Black]");

    // Renamed, the items keep the style; a name in use or a built-in one is refused.
    s.execute("style.object.edit", &json!({"name": name, "rename": "Framed"})).unwrap();
    assert_eq!(item(&s, a).object_style, "Framed");
    assert!(s.doc().unwrap().doc.styles.object_style(&name).is_none());
    assert!(s.execute("style.object.edit", &json!({"name": "Framed", "rename": "[Basic Text Frame]"})).is_err());
    assert!(s.execute("style.object.edit", &json!({"name": "[Basic Graphics Frame]", "rename": "Mine"})).is_err());
    assert!(s.execute("style.object.edit", &json!({"name": "Framed", "corners": {"size": "big"}})).is_err());
    // A negative stroke weight is refused when creating a style as when editing one.
    let styles = s.doc().unwrap().doc.styles.object.len();
    for cmd in ["style.object.create", "style.object.edit"] {
        let e = s.execute(cmd, &json!({"name": "Framed", "stroke": {"weight": -3}})).unwrap_err();
        assert!(e.to_string().contains("stroke weight"), "{cmd}: {e}");
        for tint in [-1.0, 1.5] {
            let e = s.execute(cmd, &json!({"name": "Framed", "stroke": {"tint": tint}})).unwrap_err();
            assert!(e.to_string().contains("stroke tint"), "{cmd}: {e}");
        }
    }
    assert_eq!(s.doc().unwrap().doc.styles.object.len(), styles);
    // null: the style stops setting corners, the items keep theirs.
    s.execute("style.object.edit", &json!({"name": "Framed", "corners": null})).unwrap();
    assert!(s.doc().unwrap().doc.styles.object_style("Framed").unwrap().corners.is_none());
    assert_eq!(item(&s, a).corners.corners[0].size, 30.0);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(item(&s, a).object_style, name);
}

/// The course's chapter 39 (nested object styles): an object style carries a paragraph style,
/// with Apply Next Style a chain of them, and text frame options. Applying it styles the frame's
/// text; editing it moves the frames that still follow it, not one whose text took another style,
/// which Clear Overrides puts back.
#[test]
fn object_styles_carry_a_paragraph_style_and_text_frame_options() {
    use designcraft_doc::ItemId;
    let mut s = session();
    s.execute("style.paragraph.create", &json!({"name": "Body Text"})).unwrap();
    s.execute(
        "style.paragraph.create",
        &json!({"name": "Drop Cap First Paragraph", "nextStyle": "Body Text", "para": {"dropCapLines": 3, "dropCapChars": 1}}),
    )
    .unwrap();
    let name = "Text Box Drop Cap";
    s.execute(
        "style.object.create",
        &json!({"name": name, "fromSelection": false, "paragraphStyle": "Drop Cap First Paragraph", "applyNextStyle": true, "textFrame": {"inset": [4, 4, 4, 4]}}),
    )
    .unwrap();
    let frame = |s: &mut Session, x: f64, text: &str| {
        let r = s.execute("frame.create", &json!({"rect": [x, 36, x + 200.0, 300], "content": "text", "text": text, "caret": false})).unwrap();
        (r["id"].as_u64().unwrap(), r["story"].clone())
    };
    let ((a, _), (b, b_story)) = (frame(&mut s, 36.0, "One\nTwo\nThree"), frame(&mut s, 300.0, "Alone"));
    s.execute("style.object.apply", &json!({"name": name, "ids": [a, b]})).unwrap();
    let styles_of = |s: &Session, id: u64| {
        let d = &s.doc().unwrap().doc;
        let sid = d.item(ItemId(id)).unwrap().text_frame().unwrap().story;
        d.story(sid).unwrap().paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>()
    };
    let options = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().text_frame().unwrap().options.clone();
    assert_eq!(styles_of(&s, a), ["Drop Cap First Paragraph", "Body Text", "Body Text"], "Apply Next Style");
    assert_eq!(styles_of(&s, b), ["Drop Cap First Paragraph"]);
    assert_eq!(options(&s, a).inset, [4.0; 4]);

    // b's text takes another paragraph style: its own, kept when the object style changes.
    s.execute("text.select", &json!({"story": b_story, "anchor": 0, "focus": 5})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Body Text"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Box Body Text"})).unwrap();
    let r = s
        .execute("style.object.edit", &json!({"name": name, "paragraphStyle": "Box Body Text", "applyNextStyle": false, "textFrame": {"columns": 2}}))
        .unwrap();
    assert_eq!((r["updated"].as_u64(), r["restyled"].as_u64()), (Some(2), Some(1)));
    assert_eq!(styles_of(&s, a), ["Box Body Text"; 3]);
    assert_eq!(styles_of(&s, b), ["Body Text"], "its own style stays");
    assert_eq!((options(&s, a).columns, options(&s, a).inset, options(&s, b).columns), (2, [4.0; 4], 2));
    s.execute("style.object.clearOverrides", &json!({"ids": [b]})).unwrap();
    assert_eq!(styles_of(&s, b), ["Box Body Text"]);

    // Refused: an unknown paragraph style, no columns, a negative inset, a word for a switch.
    for bad in [
        json!({"paragraphStyle": "Nope"}),
        json!({"paragraphStyle": 3}),
        json!({"textFrame": {"columns": 0}}),
        json!({"textFrame": {"inset": [-1, 0, 0, 0]}}),
        json!({"applyNextStyle": "yes"}),
    ] {
        let mut p = bad.clone();
        p["name"] = json!(name);
        assert!(s.execute("style.object.edit", &p).is_err(), "{bad}");
        assert!(s.execute("style.object.create", &p).is_err(), "{bad}");
    }
    // null: the style no longer sets a paragraph style or frame options; the frames keep theirs.
    s.execute("style.object.edit", &json!({"name": name, "paragraphStyle": null, "textFrame": null})).unwrap();
    let os = s.doc().unwrap().doc.styles.object_style(name).cloned().unwrap();
    assert!(os.paragraph_style.is_none() && os.text_frame.is_none());
    assert_eq!((styles_of(&s, a), options(&s, a).columns), (vec!["Box Body Text".to_string(); 3], 2));
}

/// An object style's Text Frame General Options set the columns, insets, vertical justification
/// and Ignore Text Wrap only: a frame keeps its auto-size and column rule, follows an edit of the
/// style while its General options are the style's, and keeps the settings through save and open.
/// Applying a style that changes nothing records no undo step, threaded frames share one Next
/// Style chain, and keys outside the General options are refused.
#[test]
fn object_style_text_frame_general_options_leave_the_other_frame_settings() {
    use designcraft_doc::{AutoSize, ItemId, VerticalJustification};
    let mut s = session();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Lead", "nextStyle": "Body"})).unwrap();
    let name = "Callout";
    s.execute(
        "style.object.create",
        &json!({"name": name, "fromSelection": false, "paragraphStyle": "Lead", "applyNextStyle": true,
                "textFrame": {"inset": 6, "verticalJustification": "center"}}),
    )
    .unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 156, 200], "content": "text", "text": "One\nTwo", "caret": false})).unwrap();
    let a = r["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200, 36, 320, 200], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.textFrameOptions", &json!({"ids": [a], "autoSize": "heightOnly", "columnRule": true})).unwrap();
    s.execute("style.object.apply", &json!({"name": name, "ids": [a]})).unwrap();
    let options = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().text_frame().unwrap().options.clone();
    let o = options(&s, a);
    assert_eq!((o.inset, o.vertical_justification), ([6.0; 4], VerticalJustification::Center));
    assert_eq!((o.auto_size, o.column_rule), (AutoSize::HeightOnly, true), "the frame's own auto-size and column rule stay");

    // Applying it again changes nothing and records no undo step.
    let undo = |s: &Session| s.doc().unwrap().history.undo.len();
    let before = undo(&s);
    s.execute("style.object.apply", &json!({"name": name, "ids": [a]})).unwrap();
    assert_eq!(undo(&s), before, "no undo step when nothing changes");

    // The frame differs from the style's options only in auto-size, so it follows the edit.
    let r = s.execute("style.object.edit", &json!({"name": name, "textFrame": {"inset": [1, 2, 3, 4], "ignoreWrap": true}})).unwrap();
    assert_eq!(r["updated"], 1);
    let o = options(&s, a);
    assert_eq!((o.inset, o.ignore_wrap, o.auto_size), ([1.0, 2.0, 3.0, 4.0], true, AutoSize::HeightOnly));
    // Each option follows on its own: the frame's own inset stays and the new column count arrives.
    s.execute("object.textFrameOptions", &json!({"ids": [a], "inset": 9})).unwrap();
    s.execute("style.object.edit", &json!({"name": name, "textFrame": {"columns": 3}})).unwrap();
    let o = options(&s, a);
    assert_eq!((o.columns, o.inset), (3, [9.0; 4]));

    // Threaded frames: the story's paragraphs take one Next Style chain across both frames.
    s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
    s.execute("style.object.apply", &json!({"name": name, "ids": [a, b]})).unwrap();
    let d = &s.doc().unwrap().doc;
    let sid = d.item(ItemId(a)).unwrap().text_frame().unwrap().story;
    assert_eq!(d.item(ItemId(b)).unwrap().text_frame().unwrap().story, sid);
    assert_eq!(d.story(sid).unwrap().paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Lead", "Body"]);

    // Save and open keep the style's General options and Apply Next Style.
    let bytes = s.execute("file.serialize", &json!({})).unwrap();
    let mut back = Session::new();
    back.execute("file.openBytes", &json!({"name": "copy", "base64": bytes["base64"]})).unwrap();
    let os = back.doc().unwrap().doc.styles.object_style(name).cloned().unwrap();
    assert!(os.apply_next_style);
    assert_eq!(os.text_frame.map(|t| (t.inset, t.ignore_wrap)), Some(([1.0, 2.0, 3.0, 4.0], true)));

    // Keys outside the General options, a misspelled key and a word for the inset are refused.
    for bad in [json!({"autoSize": "heightOnly"}), json!({"insets": 4}), json!({"inset": "wide"}), json!({"verticalJustification": "middle"})] {
        let p = json!({"name": name, "textFrame": bad});
        assert!(s.execute("style.object.edit", &p).is_err(), "{bad}");
    }
    // A style that already holds 60 columns (as a file can give it) takes other edits, and 60
    // given again is refused.
    {
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let st = d.styles_mut().object.iter_mut().find(|o| o.name == name).unwrap();
        st.text_frame.as_mut().unwrap().columns = 60;
    }
    s.execute("style.object.edit", &json!({"name": name, "textFrame": {"inset": 2}})).unwrap();
    assert!(s.execute("style.object.edit", &json!({"name": name, "textFrame": {"columns": 60}})).is_err());
}

/// A new text frame takes every part of the default text frame style: its Text Frame General
/// Options (insets, columns, vertical justification), its paragraph style, fill, stroke, corners
/// and effects. A new graphic frame takes the default graphic frame style's fill, stroke, corners
/// and effects. Each is one undo step.
#[test]
fn new_frames_take_their_whole_default_object_style() {
    use designcraft_doc::{BASIC_GRAPHICS_FRAME, BASIC_TEXT_FRAME, ItemId, VerticalJustification};
    let mut s = session();
    s.execute("style.paragraph.create", &json!({"name": "Box Text"})).unwrap();
    s.execute(
        "style.object.edit",
        &json!({"name": BASIC_TEXT_FRAME, "paragraphStyle": "Box Text", "fill": "[Paper]", "stroke": {"swatch": "[Black]", "weight": 3},
                "corners": {"shape": "rounded", "size": 8}, "feather": 4,
                "textFrame": {"inset": 6, "columns": 2, "verticalJustification": "center"}}),
    )
    .unwrap();
    s.execute(
        "style.object.edit",
        &json!({"name": BASIC_GRAPHICS_FRAME, "fill": "[Paper]", "stroke": {"swatch": "[Black]", "weight": 2}, "corners": {"shape": "rounded", "size": 5}, "feather": 3}),
    )
    .unwrap();
    let item = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().clone();
    let undo = |s: &Session| s.doc().unwrap().history.undo.len();

    let before = undo(&s);
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 236, 236], "content": "text", "text": "One\nTwo", "caret": false})).unwrap();
    assert_eq!(undo(&s), before + 1);
    let t = item(&s, r["id"].as_u64().unwrap());
    let o = &t.text_frame().unwrap().options;
    assert_eq!((o.inset, o.columns, o.vertical_justification), ([6.0; 4], 2, VerticalJustification::Center));
    assert_eq!((t.fill.swatch.as_str(), t.stroke.weight, t.effects.feather), ("[Paper]", 3.0, 4.0));
    assert!(!t.corners.is_none(), "the style's corners");
    let d = &s.doc().unwrap().doc;
    let st = d.story(t.text_frame().unwrap().story).unwrap();
    assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Box Text", "Box Text"]);
    // An oval text frame takes the style too.
    let r = s.execute("frame.create", &json!({"rect": [300, 36, 500, 236], "content": "text", "shape": "ellipse"})).unwrap();
    let e = item(&s, r["id"].as_u64().unwrap());
    assert_eq!((e.text_frame().unwrap().options.columns, e.fill.swatch.as_str()), (2, "[Paper]"));

    let before = undo(&s);
    let g = s.execute("frame.create", &json!({"rect": [36, 300, 136, 400], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(undo(&s), before + 1);
    let g = item(&s, g);
    assert_eq!(
        (g.object_style.as_str(), g.fill.swatch.as_str(), g.stroke.swatch.as_str(), g.stroke.weight, g.effects.feather),
        (BASIC_GRAPHICS_FRAME, "[Paper]", "[Black]", 2.0, 3.0)
    );
    assert!(!g.corners.is_none(), "the style's corners");
    // Applying the style to the new frames changes nothing: they already have all of it.
    let rev = s.doc().unwrap().revision;
    s.execute("style.object.apply", &json!({"name": BASIC_GRAPHICS_FRAME, "ids": [g.id.0]})).unwrap();
    s.execute("style.object.apply", &json!({"name": BASIC_TEXT_FRAME, "ids": [t.id.0]})).unwrap();
    assert_eq!(s.doc().unwrap().revision, rev);
}

/// In a new document the built-in graphic frame style sets no stroke, so a new graphic frame and a
/// placed image have no border.
#[test]
fn new_graphic_frames_have_no_stroke_in_a_new_document() {
    use designcraft_color::swatch::NONE as NONE_SWATCH;
    use designcraft_doc::{BASIC_GRAPHICS_FRAME, ItemId};
    let mut s = session();
    let style = s.doc().unwrap().doc.styles.object_style(BASIC_GRAPHICS_FRAME).unwrap().stroke.clone();
    assert_eq!(style.map(|st| st.swatch), Some(NONE_SWATCH.to_string()));
    let g = s.execute("frame.create", &json!({"rect": [36, 36, 136, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.item(ItemId(g)).unwrap().stroke.swatch, NONE_SWATCH);
}

/// A stroke added to a style that set none reaches a drawn shape still carrying its default 1 pt
/// stroke and a frame with none, and leaves a shape or text frame with its own stroke.
#[test]
fn a_stroke_added_to_an_object_style_reaches_default_strokes() {
    use designcraft_doc::ItemId;
    let mut s = session();
    s.execute("style.object.create", &json!({"name": "Boxed", "fromSelection": false})).unwrap();
    let frame = |s: &mut Session, x: f64, content: &str| {
        s.execute("frame.create", &json!({"rect": [x, 36, x + 50.0, 86], "content": content, "caret": false})).unwrap()["id"].as_u64().unwrap()
    };
    let (shape, text, own) = (frame(&mut s, 36.0, "unassigned"), frame(&mut s, 100.0, "text"), frame(&mut s, 200.0, "unassigned"));
    let stroked_text = frame(&mut s, 300.0, "text");
    s.execute("object.stroke", &json!({"ids": [own], "weight": 9})).unwrap();
    s.execute("object.stroke", &json!({"ids": [stroked_text], "weight": 1})).unwrap();
    s.execute("style.object.apply", &json!({"name": "Boxed", "ids": [shape, text, own, stroked_text]})).unwrap();
    let r = s.execute("style.object.edit", &json!({"name": "Boxed", "stroke": {"weight": 4}})).unwrap();
    assert_eq!(r["updated"], 2, "{r}");
    let weight = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().stroke.weight;
    assert_eq!((weight(&s, shape), weight(&s, text), weight(&s, own)), (4.0, 4.0, 9.0));
    assert_eq!(weight(&s, stroked_text), 1.0, "a text frame's own 1 pt stroke stays");
}

/// A paragraph-style edit of an object style reaches each paragraph still in the old style, and a
/// paragraph given another style keeps it.
#[test]
fn an_object_style_edit_restyles_paragraph_by_paragraph() {
    use designcraft_doc::ItemId;
    let mut s = session();
    for n in ["Body", "Lead", "Own"] {
        s.execute("style.paragraph.create", &json!({"name": n})).unwrap();
    }
    s.execute("style.object.create", &json!({"name": "Boxed", "fromSelection": false, "paragraphStyle": "Body"})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 336], "content": "text", "text": "One\nTwo\nThree", "caret": false})).unwrap();
    let (id, story) = (r["id"].as_u64().unwrap(), r["story"].clone());
    s.execute("style.object.apply", &json!({"name": "Boxed", "ids": [id]})).unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 4, "focus": 7})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Own"})).unwrap();
    s.execute("style.object.edit", &json!({"name": "Boxed", "paragraphStyle": "Lead"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let sid = d.item(ItemId(id)).unwrap().text_frame().unwrap().story;
    assert_eq!(d.story(sid).unwrap().paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Lead", "Own", "Lead"]);
}

/// A text frame anchored in a story (as IDML import places one) takes a new paragraph style of
/// its object style like a frame on the page.
#[test]
fn an_object_style_edit_restyles_an_anchored_text_frame() {
    use designcraft_doc::ItemId;
    let mut s = session();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Lead"})).unwrap();
    s.execute("style.object.create", &json!({"name": "Sidebar", "fromSelection": false, "paragraphStyle": "Body"})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 136, 86], "content": "text", "text": "Inner", "caret": false})).unwrap();
    let (inner, inner_story) = (ItemId(r["id"].as_u64().unwrap()), designcraft_doc::StoryId(r["story"].as_u64().unwrap()));
    s.execute("style.object.apply", &json!({"name": "Sidebar", "ids": [inner.0]})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 200, 400, 400], "content": "text", "text": "Before after.", "caret": false})).unwrap();
    let host = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    {
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let it = d.item(inner).unwrap().clone();
        std::sync::Arc::make_mut(&mut d.spreads[0]).items.retain(|i| i.id != inner);
        d.story_mut(host).unwrap().insert_object(7, designcraft_doc::AnchoredObject::new(it, Default::default()));
    }
    let r = s.execute("style.object.edit", &json!({"name": "Sidebar", "paragraphStyle": "Lead"})).unwrap();
    assert_eq!(r["restyled"], 1, "{r}");
    assert_eq!(s.doc().unwrap().doc.story(inner_story).unwrap().paras[0].style, "Lead");
}

#[test]
fn object_style_effects_reach_grouped_and_anchored_items() {
    use designcraft_doc::ItemId;
    let mut s = session();
    let frame = |s: &mut Session, x: f64| {
        s.execute("frame.create", &json!({"rect": [x, 36, x + 50.0, 86], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap()
    };
    let (a, b, c) = (frame(&mut s, 36.0), frame(&mut s, 100.0), frame(&mut s, 200.0));
    s.execute("style.object.create", &json!({"name": "Photo", "fromSelection": false, "dropShadow": {"on": true}})).unwrap();
    s.execute("style.object.apply", &json!({"name": "Photo", "ids": [a, b, c]})).unwrap();
    s.execute("object.group", &json!({"ids": [a, b]})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 200, 400, 400], "content": "text", "text": "Before after."})).unwrap();
    let sid = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("anchored.insert", &json!({"ids": [c], "story": sid.0, "pos": 7})).unwrap();

    let r = s.execute("style.object.edit", &json!({"name": "Photo", "dropShadow": {"size": 25}})).unwrap();
    assert_eq!(r["updated"], 3);
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.item(ItemId(a)).unwrap().effects.drop_shadow.size, 25.0);
    assert_eq!(d.story(sid).unwrap().objects[0].item.effects.drop_shadow.size, 25.0);

    // Values that aren't finite numbers are refused (an f32 opacity of 1e39 is infinite); the
    // others are clamped, and the document still saves and opens.
    assert!(s.execute("style.object.edit", &json!({"name": "Photo", "dropShadow": {"opacity": 1e39}})).is_err());
    assert!(s.execute("object.dropShadow", &json!({"opacity": 1e39, "ids": [b]})).is_err());
    assert!(s.execute("style.object.edit", &json!({"name": "Photo", "dropShadow": {"size": "big"}})).is_err());
    s.execute("style.object.edit", &json!({"name": "Photo", "dropShadow": {"opacity": 3, "size": -5}})).unwrap();
    s.execute("object.innerShadow", &json!({"on": true, "distance": -2, "ids": [b]})).unwrap();
    let d = &s.doc().unwrap().doc;
    let ds = &d.styles.object_style("Photo").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert_eq!((ds.opacity, ds.size), (1.0, 0.0));
    assert_eq!(d.item(ItemId(b)).unwrap().effects.inner_shadow.distance, 0.0);
    let bytes = s.execute("file.serialize", &json!({})).unwrap();
    let mut back = Session::new();
    back.execute("file.openBytes", &json!({"name": "copy", "base64": bytes["base64"]})).unwrap();
    assert_eq!(back.doc().unwrap().doc.styles.object_style("Photo").unwrap().effects.as_ref().unwrap().drop_shadow.opacity, 1.0);
}

/// `png` (a PNG file's bytes) made larger than the auto-embed limit for small bitmaps (48 KiB) by
/// a private ancillary chunk of noise before `IEND`, which decoders skip: placed or relinked from
/// disk, it links instead of being kept in the document. Its pixels stay as they were, so two
/// files of one length stay of one length.
pub(crate) fn past_auto_embed(png: &[u8]) -> Vec<u8> {
    const PAD: u32 = 64 * 1024;
    let iend = png.len().checked_sub(12).filter(|&at| png.starts_with(b"\x89PNG\r\n\x1a\n") && &png[at + 4..at + 8] == b"IEND");
    let at = iend.expect("a PNG ending in IEND");
    let crc32 = |bytes: &[u8]| {
        let mut c = !0u32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    };
    // Ancillary, private, safe to copy; xorshift bytes, which don't compress.
    let mut body = b"dcPd".to_vec();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    body.extend((0..PAD).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x.to_le_bytes()[0]
    }));
    let crc = crc32(&body);
    [&png[..at], &PAD.to_be_bytes()[..], &body[..], &crc.to_be_bytes()[..], &png[at..]].concat()
}

/// Unicode text per page, through hayro's interpreter (ToUnicode / ActualText).
pub(crate) fn pdf_text(bytes: &[u8]) -> Vec<String> {
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };
    struct Ex(String);
    impl Device<'_> for Ex {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &Paint<'_>, _: &PathDrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, g: &Glyph<'_>, _: kurbo::Affine, _: kurbo::Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
            match g.as_unicode() {
                Some(hayro_cmap::BfString::Char(c)) => self.0.push(c),
                Some(hayro_cmap::BfString::String(s)) => self.0.push_str(&s),
                None => self.0.push('\u{FFFD}'),
            }
        }
        fn draw_image(&mut self, _: Image<'_, '_>, _: kurbo::Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }
    let pdf = hayro_syntax::Pdf::new(bytes.to_vec()).expect("valid PDF");
    let cache = InterpreterCache::new();
    pdf.pages()
        .iter()
        .map(|page| {
            let mut ctx =
                Context::new(kurbo::Affine::IDENTITY, kurbo::Rect::new(0.0, 0.0, 1.0, 1.0), &cache, pdf.xref(), InterpreterSettings::default());
            let mut ex = Ex(String::new());
            interpret_page(page, &mut ctx, &mut ex);
            ex.0
        })
        .collect()
}

#[test]
fn export_pdf_of_the_sample() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let r = s.execute("file.exportPdf", &json!({"bleed": true, "marks": true})).unwrap();
    assert_eq!(r["pages"], 4);
    let bytes = cmd::base64_decode(r["base64"].as_str().unwrap());
    assert!(bytes.starts_with(b"%PDF-"));
    let pdf = hayro_syntax::Pdf::new(bytes.clone()).expect("parse");
    assert_eq!(pdf.pages().len(), 4);
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/FontFile2") || raw.contains("/FontFile3"), "fonts embedded");
    let text = pdf_text(&bytes);
    let all: String = text.join("\n");
    assert!(all.contains("Notes on the Grid"), "{all}");
    // Page range + spreads + file output.
    let dir = std::env::temp_dir().join(format!("dc-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.pdf");
    let r = s.execute("file.exportPdf", &json!({"path": path.to_string_lossy(), "pages": "2-3", "spreads": true})).unwrap();
    assert_eq!(r["pages"], 1, "pages 2–3 are one spread");
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"));
    std::fs::remove_dir_all(&dir).ok();
    assert!(s.execute("file.exportPdf", &json!({"pages": "9"})).is_err());
    assert!(s.execute("file.exportPdf", &json!({"standard": "bogus"})).is_err());
}

/// A value the object (or the new-shape default) already has records no undo step.
#[test]
fn unchanged_object_values_add_no_undo_step() {
    let mut s = session();
    let id = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200]})).unwrap()["id"].as_u64().unwrap();
    let steps = |s: &Session| s.doc().unwrap().history.undo.len();
    for ids in [json!([id]), json!([])] {
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        let before = steps(&s);
        for (k, (cmd, params)) in [("object.fill", json!({"swatch": "[Black]"})), ("object.defaultFillStroke", json!({}))].iter().enumerate() {
            s.execute(cmd, params).unwrap();
            assert_eq!(steps(&s), before + k + 1, "{cmd} {ids}");
            let doc = s.doc().unwrap().doc.clone();
            s.execute(cmd, params).unwrap();
            assert_eq!(steps(&s), before + k + 1, "{cmd} {ids} again");
            assert!(std::sync::Arc::ptr_eq(&doc, &s.doc().unwrap().doc), "{cmd} {ids}");
        }
    }
    // Hiding a hidden object changes nothing either, but still deselects it.
    s.execute("object.hide", &json!({"ids": [id]})).unwrap();
    s.execute("selection.set", &json!({"ids": [id]})).unwrap();
    let before = steps(&s);
    s.execute("object.hide", &json!({"ids": [id]})).unwrap();
    assert_eq!(steps(&s), before);
    assert!(s.doc().unwrap().selection.items.is_empty());
}

#[test]
fn object_set_flags_and_wrap_invert() {
    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200]})).unwrap();
    let id = r["id"].as_u64().unwrap();
    let item = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).cloned().unwrap();
    s.execute("object.setFlags", &json!({"ids": [id], "hidden": true})).unwrap();
    assert!(item(&s).hidden);
    s.execute("object.setFlags", &json!({"ids": [id], "hidden": false, "locked": true})).unwrap();
    assert!(!item(&s).hidden && item(&s).locked);
    s.execute("object.setFlags", &json!({"ids": [id], "locked": false})).unwrap();
    assert!(!item(&s).locked);
    s.execute("selection.set", &json!({"ids": [id]})).unwrap();
    s.execute("object.textWrap", &json!({"mode": "boundingBox", "invert": true})).unwrap();
    assert!(item(&s).wrap.invert);
    // Side and contour type keep the mode; unknown contour types aren't accepted.
    s.execute("object.textWrap", &json!({"mode": "contour"})).unwrap();
    s.execute("object.textWrap", &json!({"side": "largestArea", "contour": "graphicFrame"})).unwrap();
    let w = item(&s).wrap;
    assert_eq!(
        (w.mode, w.side, w.contour),
        (designcraft_doc::WrapMode::Contour, designcraft_doc::WrapSide::LargestArea, designcraft_doc::ContourType::GraphicFrame)
    );
    assert!(s.execute("object.textWrap", &json!({"contour": "imagePath"})).is_err());
    assert!(s.execute("object.textWrap", &json!({"side": "middle"})).is_err());
}

#[test]
fn text_wrap_on_selected_content_sets_the_graphic_wrap() {
    let mut s = session();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.execute("place.load", &json!({"base64": cmd::base64_encode(&png)})).unwrap();
    s.execute("place.drop", &json!({"frame": f})).unwrap();
    let item = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).cloned().unwrap();
    s.execute("selection.set", &json!({"ids": [f], "content": true})).unwrap();
    s.execute("object.textWrap", &json!({"mode": "boundingBox", "offset": 4})).unwrap();
    let it = item(&s);
    assert_eq!(it.wrap.mode, designcraft_doc::WrapMode::None, "the frame keeps no wrap");
    let g = it.graphic().unwrap();
    assert_eq!((g.wrap.mode, g.wrap.offsets), (designcraft_doc::WrapMode::BoundingBox, [4.0; 4]));
    // The frame selected: the frame's own wrap.
    s.execute("selection.set", &json!({"ids": [f]})).unwrap();
    s.execute("object.textWrap", &json!({"mode": "jumpObject"})).unwrap();
    let it = item(&s);
    assert_eq!((it.wrap.mode, it.graphic().unwrap().wrap.mode), (designcraft_doc::WrapMode::JumpObject, designcraft_doc::WrapMode::BoundingBox));
}

#[test]
fn custom_wrap_path_follows_resize_and_yields_to_offsets() {
    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.textWrap", &json!({"mode": "boundingBox"})).unwrap();
    let inner = s.doc().unwrap().doc.item(id).unwrap().path.clone();
    let custom = designcraft_geom::PathData::single(designcraft_geom::SubPath::polyline(
        &[designcraft_geom::Point::new(0.0, 0.0), designcraft_geom::Point::new(40.0, 0.0), designcraft_geom::Point::new(0.0, 100.0)],
        true,
    ));
    s.edit(|d, _| {
        if let Some(it) = d.item_mut(id) {
            it.wrap.path = Some(Box::new(custom.clone()));
        }
        Ok(())
    })
    .unwrap();
    let wrap_path = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().wrap.path.as_deref().cloned();
    // Side and mode keep the boundary.
    s.execute("object.textWrap", &json!({"side": "rightSide"})).unwrap();
    s.execute("object.textWrap", &json!({"mode": "contour"})).unwrap();
    assert_eq!(wrap_path(&s), Some(custom.clone()));
    // Resizing scales it with the frame's path.
    let b = inner.bounds().unwrap();
    let to = [b.x0, b.y0, b.x0 + 2.0 * b.width(), b.y1];
    s.execute("transform.resize", &json!({"from": [b.x0, b.y0, b.x1, b.y1], "to": to})).unwrap();
    let w = wrap_path(&s).unwrap().bounds().unwrap();
    assert!((w.width() - 80.0).abs() < 1e-6 && (w.height() - 100.0).abs() < 1e-6, "{w:?}");
    // Offsets that are all null change nothing, so the boundary stays.
    s.execute("object.textWrap", &json!({"mode": null, "offset": [null, null, null, null]})).unwrap();
    assert!(wrap_path(&s).is_some(), "an all-null offset keeps the custom boundary");
    // An offset rebuilds the wrap from the frame.
    s.execute("object.textWrap", &json!({"offset": 6})).unwrap();
    assert_eq!(wrap_path(&s), None);
}

#[test]
fn gridify_while_drawing_frames() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    let n0 = s.doc().unwrap().doc.spreads[0].items.len();
    s.set_tool("rectangleFrame");
    let v = ViewInfo::at_zoom(1.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 312.0, 212.0), v).unwrap();
    for k in [ToolKey::Right, ToolKey::Right, ToolKey::Up, ToolKey::Left] {
        assert!(s.tool_key(k, Mods::default(), v).unwrap(), "arrow keys gridify while dragging");
    }
    s.pointer(&PointerEvent::new(PointerKind::Up, 312.0, 212.0), v).unwrap();
    let d = &s.doc().unwrap().doc;
    let new: Vec<_> = d.spreads[0].items.iter().skip(n0).map(|i| i.bounds()).collect();
    assert_eq!(new.len(), 4, "2 columns × 2 rows");
    assert!((new[0].width() - 100.0).abs() < 1e-6 && (new[1].x0 - 212.0).abs() < 1e-6, "12 pt gutters: {new:?}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), n0, "one undo step");
}

#[test]
fn gap_tool_drag_moves_the_gap() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 300]})).unwrap()["id"].as_u64().unwrap();
    s.set_tool("gap");
    let v = ViewInfo::at_zoom(1.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 250.0, 200.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 270.0, 205.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 270.0, 205.0), v).unwrap();
    // The gap between the frame and the page's right edge: the frame's right side moved 20.
    let b = s.doc().unwrap().doc.item(designcraft_doc::ItemId(a)).unwrap().bounds();
    assert_eq!(b.x1, 220.0, "{b:?}");
    assert_eq!(s.doc().unwrap().history.undo.len(), 2, "create + one gap move");
}

#[test]
fn gap_tool_drag_moves_entire_column_and_shift_moves_adjacent_pair() {
    use designcraft_tools::{Mods, Overlay, PointerEvent, PointerKind};
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
    let c = s.execute("frame.create", &json!({"rect": [100, 220, 200, 320]})).unwrap()["id"].as_u64().unwrap();
    let d = s.execute("frame.create", &json!({"rect": [220, 220, 320, 320]})).unwrap()["id"].as_u64().unwrap();
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let v = ViewInfo::at_zoom(1.0);
    s.set_tool("gap");

    // Plain drag between A and B moves the entire column (all 4 frames) and shifts the highlight live.
    let p0 = at(210.0, 150.0);
    let p1 = at(235.0, 150.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    let moved_gap = s
        .overlays(v)
        .into_iter()
        .find_map(|o| if let Overlay::GapArea { rect, vertical: true } = o { Some(rect) } else { None })
        .expect("live gap highlight during drag");
    let expected_x0 = at(225.0, 100.0).x;
    assert!((moved_gap.x0 - expected_x0).abs() < 1e-6, "highlight should follow the moved gap: {moved_gap:?}");
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
    assert_eq!((bb(&s, a).x1, bb(&s, b).x0, bb(&s, c).x1, bb(&s, d).x0), (225.0, 245.0, 225.0, 245.0));

    // Shift-drag moves only the directly adjacent pair (A and B), leaving C and D unchanged.
    let shift = Mods { shift: true, ..Default::default() };
    let q0 = at(235.0, 150.0);
    let q1 = at(220.0, 150.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, q0.x, q0.y).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, q1.x, q1.y).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, q1.x, q1.y).with_mods(shift), v).unwrap();
    assert_eq!((bb(&s, a).x1, bb(&s, b).x0), (210.0, 230.0));
    assert_eq!((bb(&s, c).x1, bb(&s, d).x0), (225.0, 245.0), "lower row stays put under Shift");

    // Realign A and B with C and D, then drag without Shift and press Shift on release without
    // moving the pointer: only the adjacent pair commits.
    s.execute("gap.move", &json!({"at": [220, 150], "delta": 15, "adjacentOnly": true})).unwrap();
    let r0 = at(235.0, 150.0);
    let r1 = at(220.0, 150.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, r0.x, r0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, r1.x, r1.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, r1.x, r1.y).with_mods(shift), v).unwrap();
    assert_eq!((bb(&s, a).x1, bb(&s, b).x0), (210.0, 230.0));
    assert_eq!((bb(&s, c).x1, bb(&s, d).x0), (225.0, 245.0), "lower row stays put when Shift is pressed on release");

    // Conversely, dragging with Shift and releasing Shift before Up commits the full column.
    s.execute("gap.move", &json!({"at": [220, 150], "delta": 15, "adjacentOnly": true})).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, r0.x, r0.y).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, r1.x, r1.y).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, r1.x, r1.y), v).unwrap();
    assert_eq!((bb(&s, a).x1, bb(&s, b).x0, bb(&s, c).x1, bb(&s, d).x0), (210.0, 230.0, 210.0, 230.0));
}

#[test]
fn gap_tool_shift_toggle_snaps_against_snapshot_not_previous_preview() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};
    let shift = Mods { shift: true, ..Default::default() };
    let v = ViewInfo::at_zoom(1.0);
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    for on_release in [true, false] {
        let mut s = session();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
        let c = s.execute("frame.create", &json!({"rect": [100, 220, 200, 320]})).unwrap()["id"].as_u64().unwrap();
        let d = s.execute("frame.create", &json!({"rect": [220, 220, 320, 320]})).unwrap()["id"].as_u64().unwrap();
        let layout = s.layout();
        let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
        s.set_tool("gap");

        // Drag right by 18 without Shift (live preview moves all 4 edges to 218/238), then add
        // Shift either on release or on a follow-up drag. Snapping must see the restored snapshot's
        // lower edges (200/220) and snap the upper left edge 218 -> 220 (delta = 20), not 218 -> 218.
        let p0 = at(210.0, 150.0);
        let p1 = at(228.0, 150.0);
        s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
        if !on_release {
            s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y).with_mods(shift), v).unwrap();
        }
        s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y).with_mods(shift), v).unwrap();
        assert_eq!((bb(&s, c).x1, bb(&s, d).x0), (200.0, 220.0), "lower row restored (on_release={on_release})");
        assert_eq!(
            (bb(&s, a).x1, bb(&s, b).x0),
            (220.0, 240.0),
            "upper row should snap to snapshot's 220 edge, not transient preview's 218 (on_release={on_release})"
        );
    }
}

#[test]
fn gap_tool_release_after_document_switch_leaves_other_document_interaction_intact() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};
    let shift = Mods { shift: true, ..Default::default() };
    let v = ViewInfo::at_zoom(1.0);
    let mut s = Session::new();

    // Document A (index 0) and Document B (index 1), each with a 2×2 grid.
    let make_grid = |s: &mut Session| {
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
        let c = s.execute("frame.create", &json!({"rect": [100, 220, 200, 320]})).unwrap()["id"].as_u64().unwrap();
        let d = s.execute("frame.create", &json!({"rect": [220, 220, 320, 320]})).unwrap()["id"].as_u64().unwrap();
        (a, b, c, d)
    };
    let (a0, b0, c0, d0) = make_grid(&mut s);
    let (a1, b1, _, _) = make_grid(&mut s);
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    // Start a full-column GapTool drag in Document A.
    s.set_active(0);
    let undo_len_before = s.doc().unwrap().history.undo.len();
    s.set_tool("gap");
    let layout_a = s.layout();
    let at_a = |x: f64, y: f64| layout_a.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let p0 = at_a(210.0, 150.0);
    let p1 = at_a(230.0, 150.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();

    // Switch to Document B: old gap visuals/cursor must stay hidden (even across a Drag on B).
    s.set_active(1);
    assert!(s.overlays(v).is_empty(), "Document A gap visuals must hide on Document B");
    assert_eq!(s.cursor(p1, Mods::default(), v), designcraft_tools::Cursor::Crosshair);
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    assert!(s.overlays(v).is_empty(), "Drag on Document B must keep gap visuals hidden");
    assert_eq!(s.cursor(p1, Mods::default(), v), designcraft_tools::Cursor::Crosshair);

    // Open a separate interaction with its own preview on Document B.
    s.begin_interaction("Move").unwrap();
    s.preview("transform.move", json!({"ids": [a1], "dx": 5.0, "dy": 0.0})).unwrap();
    let b_before = (bb(&s, a1).x1, bb(&s, b1).x0);
    assert_eq!(b_before, (205.0, 220.0));

    // Releasing Document A's drag with Shift toggled while Document B is active must neither
    // overwrite Document B's preview nor commit Document B's interaction, and must cancel
    // Document A's initiating interaction cleanly without committing a pending preview.
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y).with_mods(shift), v).unwrap();
    assert_eq!(s.doc().unwrap().interaction.as_ref().map(|it| it.label.as_str()), Some("Move"));
    assert_eq!((bb(&s, a1).x1, bb(&s, b1).x0), b_before, "Document B preview must stay intact");
    s.cancel_interaction();

    s.set_active(0);
    assert!(s.doc().unwrap().interaction.is_none(), "Document A interaction must be cancelled on cross-document release");
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0, bb(&s, c0).x1, bb(&s, d0).x0), (200.0, 220.0, 200.0, 220.0));
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_len_before);

    // Switching A -> B -> A without releasing on B still lets A's drag refresh Shift and commit,
    // even when a Shift-held Drag arrives while B is active (whose preview Session discards).
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    s.set_active(1);
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y).with_mods(shift), v).unwrap();
    s.set_active(0);
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y).with_mods(shift), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (220.0, 240.0));
    assert_eq!((bb(&s, c0).x1, bb(&s, d0).x0), (200.0, 220.0));
}

#[test]
fn gap_tool_stops_at_visible_locked_header_without_resizing_header_or_other_group() {
    use designcraft_tools::{Overlay, PointerEvent, PointerKind};
    let v = ViewInfo { snap: designcraft_tools::SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    for layer_lock in [false, true] {
        let mut s = session();
        let default_layer = s.doc().unwrap().doc.default_layer().0;
        let u_l = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let u_r = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
        let locked_layer = if layer_lock {
            let id = s.execute("layer.new", &json!({"name": "Locked Header"})).unwrap()["id"].as_u64().unwrap();
            s.execute("layer.activate", &json!({"id": id})).unwrap();
            Some(id)
        } else {
            None
        };
        let header = s.execute("frame.create", &json!({"rect": [100, 220, 320, 280]})).unwrap()["id"].as_u64().unwrap();
        if let Some(lid) = locked_layer {
            s.execute("layer.set", &json!({"id": lid, "locked": true})).unwrap();
            s.execute("layer.activate", &json!({"id": default_layer})).unwrap();
        } else {
            s.execute("object.lock", &json!({"ids": [header]})).unwrap();
        }
        let l_l = s.execute("frame.create", &json!({"rect": [100, 300, 200, 400]})).unwrap()["id"].as_u64().unwrap();
        let l_r = s.execute("frame.create", &json!({"rect": [220, 300, 320, 400]})).unwrap()["id"].as_u64().unwrap();

        let header_before = bb(&s, header);
        let upper_before = (bb(&s, u_l), bb(&s, u_r));
        let layout = s.layout();
        let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
        s.set_tool("gap");

        // Hovering and dragging the lower vertical gap stops its highlight at the locked header
        // and leaves both the upper group and the locked header unchanged.
        let p0 = at(210.0, 350.0);
        let p1 = at(230.0, 350.0);
        s.pointer(&PointerEvent::new(PointerKind::Move, p0.x, p0.y), v).unwrap();
        let hover_rect = s
            .overlays(v)
            .into_iter()
            .find_map(|o| if let Overlay::GapArea { rect, vertical: true } = o { Some(rect) } else { None })
            .expect("vertical gap highlight in lower group");
        let header_bottom_y = at(200.0, 280.0).y;
        assert!(hover_rect.y0 >= header_bottom_y - 1e-6, "highlight must stop at locked header (layer_lock={layer_lock}): {hover_rect:?}");

        s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
        assert_eq!((bb(&s, l_l).x1, bb(&s, l_r).x0), (220.0, 240.0), "lower group resizes (layer_lock={layer_lock})");
        assert_eq!((bb(&s, u_l), bb(&s, u_r)), upper_before, "upper group stays unchanged (layer_lock={layer_lock})");
        assert_eq!(bb(&s, header), header_before, "locked header stays unchanged (layer_lock={layer_lock})");

        // Dragging the horizontal gap between the locked header and the lower group resizes only
        // the lower group; the highlight stops at the header and the header never resizes.
        let h0 = at(150.0, 290.0);
        let h1 = at(150.0, 305.0);
        s.pointer(&PointerEvent::new(PointerKind::Move, h0.x, h0.y), v).unwrap();
        let h_rect = s
            .overlays(v)
            .into_iter()
            .find_map(|o| if let Overlay::GapArea { rect, vertical: false } = o { Some(rect) } else { None })
            .expect("horizontal gap highlight below locked header");
        assert!((h_rect.y0 - header_bottom_y).abs() < 1e-6, "horizontal highlight starts at header bottom (layer_lock={layer_lock})");

        s.pointer(&PointerEvent::new(PointerKind::Down, h0.x, h0.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, h1.x, h1.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, h1.x, h1.y), v).unwrap();
        assert_eq!((bb(&s, l_l).y0, bb(&s, l_r).y0), (315.0, 315.0), "lower group moves down (layer_lock={layer_lock})");
        assert_eq!(bb(&s, header), header_before, "locked header never becomes a resize target (layer_lock={layer_lock})");
        assert_eq!((bb(&s, u_l), bb(&s, u_r)), upper_before, "upper group stays unchanged (layer_lock={layer_lock})");
    }
}

#[test]
fn gap_tool_works_over_locked_background() {
    use designcraft_tools::{Overlay, PointerEvent, PointerKind};
    let v = ViewInfo { snap: designcraft_tools::SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    for layer_lock in [false, true] {
        let mut s = session();
        let default_layer = s.doc().unwrap().doc.default_layer().0;
        let bg_layer = if layer_lock {
            let id = s.execute("layer.new", &json!({"name": "Locked BG"})).unwrap()["id"].as_u64().unwrap();
            s.execute("layer.move", &json!({"id": id, "to": 1})).unwrap();
            s.execute("layer.activate", &json!({"id": id})).unwrap();
            Some(id)
        } else {
            None
        };
        let bg = s.execute("frame.create", &json!({"rect": [0, 0, 500, 500]})).unwrap()["id"].as_u64().unwrap();
        if let Some(lid) = bg_layer {
            s.execute("layer.set", &json!({"id": lid, "locked": true})).unwrap();
            s.execute("layer.activate", &json!({"id": default_layer})).unwrap();
        } else {
            s.execute("object.lock", &json!({"ids": [bg]})).unwrap();
        }
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
        let bg_before = bb(&s, bg);

        let layout = s.layout();
        let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
        let p0 = at(210.0, 150.0);
        let p1 = at(230.0, 150.0);
        s.set_tool("gap");
        s.pointer(&PointerEvent::new(PointerKind::Move, p0.x, p0.y), v).unwrap();
        assert!(
            s.overlays(v).iter().any(|o| matches!(o, Overlay::GapArea { vertical: true, .. })),
            "locked background must not suppress gap highlight (layer_lock={layer_lock})"
        );
        s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
        assert_eq!((bb(&s, a).x1, bb(&s, b).x0), (220.0, 240.0), "drag works over locked background (layer_lock={layer_lock})");
        assert_eq!(bb(&s, bg), bg_before, "locked background stays unchanged (layer_lock={layer_lock})");

        s.execute("gap.move", &json!({"at": [230, 150], "delta": -10})).unwrap();
        assert_eq!((bb(&s, a).x1, bb(&s, b).x0), (210.0, 230.0), "gap.move works over locked background (layer_lock={layer_lock})");
        assert_eq!(bb(&s, bg), bg_before);
    }
}

#[test]
fn gap_tool_independent_edit_settles_before_cross_tab_release() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let v = ViewInfo { snap: designcraft_tools::SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    let mut s = session();
    let a0 = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b0 = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
    let undo_before = s.doc().unwrap().history.undo.len();

    s.execute("file.new", &json!({})).unwrap();
    let _a1 = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let _b1 = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();

    s.set_active(0);
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let p0 = at(210.0, 150.0);
    let p1 = at(230.0, 150.0);

    s.set_tool("gap");
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());

    // An independent edit in A must settle the open Gap preview with its own undo entry first.
    let extra = s.execute("frame.create", &json!({"rect": [360, 100, 420, 200]})).unwrap()["id"].as_u64().unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
    assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(extra)).is_some());
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 2);

    // A later release arriving on Document B must leave both the settled gap move and `extra` intact.
    s.set_active(1);
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
    s.set_active(0);
    assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(extra)).is_some());
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (220.0, 240.0));

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(extra)).is_none());
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (220.0, 240.0));

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (200.0, 220.0));
}

#[test]
fn tool_select_mid_drag_settles_outgoing_tool_interaction() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let v = ViewInfo { snap: designcraft_tools::SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    let mut s = session();
    let a0 = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b0 = s.execute("frame.create", &json!({"rect": [220, 100, 320, 200]})).unwrap()["id"].as_u64().unwrap();
    let undo_before = s.doc().unwrap().history.undo.len();

    s.execute("file.new", &json!({})).unwrap();
    let _a1 = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();

    // Same-document tool switch commits the outgoing Gap preview as its own undo step.
    s.set_active(0);
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let p0 = at(210.0, 150.0);
    let p1 = at(230.0, 150.0);

    s.set_tool("gap");
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    s.execute("tool.select", &json!({"tool": "selection"})).unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (220.0, 240.0));
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 1);
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (200.0, 220.0));

    // Cross-document tool switch cancels the outgoing Gap preview without touching Document B.
    s.set_tool("gap");
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    s.set_active(1);
    s.begin_interaction("Move").unwrap();
    s.execute("tool.select", &json!({"tool": "selection"})).unwrap();
    assert_eq!(s.doc().unwrap().interaction.as_ref().map(|it| it.label.as_str()), Some("Move"));
    s.cancel_interaction();

    s.set_active(0);
    assert!(s.doc().unwrap().interaction.is_none());
    assert_eq!((bb(&s, a0).x1, bb(&s, b0).x0), (200.0, 220.0));
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
}

#[test]
fn cross_document_cancel_pops_only_its_own_live_transform() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let v = ViewInfo { snap: designcraft_tools::SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();

    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();

    // Commit an initial +10 pt move so Transform Again has a prior committed entry.
    s.execute("transform.move", &json!({"ids": [a], "dx": 10.0, "dy": 0.0})).unwrap();
    assert_eq!(bb(&s, a).x0, 110.0);

    s.execute("file.new", &json!({})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();

    // Start a Selection drag on A (+30 pt), switch to B and release to cancel A's drag.
    s.set_active(0);
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let p0 = at(150.0, 150.0);
    let p1 = at(180.0, 150.0);
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    assert_eq!(bb(&s, a).x0, 140.0);

    s.set_active(1);
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();

    // Returning to A: the cancelled drag is reverted and Transform Again repeats only the prior +10 pt move.
    s.set_active(0);
    assert!(s.doc().unwrap().interaction.is_none());
    assert_eq!(bb(&s, a).x0, 110.0);
    s.execute("transform.again", &json!({"ids": [a]})).unwrap();
    assert_eq!(bb(&s, a).x0, 120.0, "cancelled cross-document move must be popped from transform history");

    // If B opened its own live transform preview before A's cross-document cancel, B's entry stays.
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x + 10.0, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x + 10.0, p1.y), v).unwrap();
    s.set_active(1);
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    s.begin_interaction("Move").unwrap();
    s.preview("transform.move", json!({"ids": [b], "dx": 25.0, "dy": 0.0})).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x + 10.0, p1.y), v).unwrap();
    s.commit_interaction().unwrap();
    assert_eq!(bb(&s, b).x0, 125.0);
    s.execute("transform.again", &json!({"ids": [b]})).unwrap();
    assert_eq!(bb(&s, b).x0, 150.0, "cancelling A must not pop B's live transform entry");
}

/// Parameters reach commands from the control channel, MCP and scripts as any JSON value.
/// Commands that add a key to their parameters (`q["fixedLayout"] = …`) panicked on an array.
#[test]
fn commands_take_non_object_params_without_panicking() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for p in [json!([1, 2]), json!("text"), json!(3), Value::Null] {
        let r = s.execute("file.exportFixedEpub", &p);
        assert!(r.is_ok(), "{p}: {r:?}");
    }
}

/// Load the text from a frame's out port with the Selection tool and click on the pasteboard:
/// a new frame is threaded there and the overset text flows into it.
#[test]
fn threading_with_the_loaded_text_cursor_on_the_sample() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let (sid, first) = d.stories.values().find(|st| st.frames.len() >= 2).map(|st| (st.id, st.frames[0])).expect("a threaded story");
    // Break the thread so the first frame is overset, and select it.
    s.execute("text.unthread", &json!({"frame": first.0})).unwrap();
    assert!(s.cache.get(&s.doc().unwrap().doc, sid, None).is_overset());
    s.execute("selection.set", &json!({"ids": [first.0]})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    let layout = s.layout();
    let port = designcraft_tools::thread::port_center(&s.doc().unwrap().doc, &layout, first, true, v.zoom).unwrap();
    let ev = |k, p: designcraft_geom::Point| PointerEvent::new(k, p.x, p.y);
    s.pointer(&ev(PointerKind::Down, port), v).unwrap();
    s.pointer(&ev(PointerKind::Up, port), v).unwrap();
    assert_eq!(s.cursor(port + designcraft_geom::Vec2::new(-2000.0, 0.0), Default::default(), v), designcraft_tools::Cursor::LoadedText);
    // On the pasteboard left of the first spread.
    let b = layout.slots[0].bounds;
    let at = designcraft_geom::Point::new(b.x0 - 300.0, b.y0 + 100.0);
    let undo = s.doc().unwrap().history.undo.len();
    s.pointer(&ev(PointerKind::Down, at), v).unwrap();
    s.pointer(&ev(PointerKind::Up, at), v).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.history.undo.len(), undo + 1, "one undo step");
    let frames = st.doc.story(sid).unwrap().frames.clone();
    assert_eq!(frames.len(), 2);
    let new = frames[1];
    assert_eq!(st.selection.items, [new]);
    let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
    assert!(cs.frames.iter().any(|f| f.frame == new && !f.range.is_empty()), "the text flows into the new frame");
    let nb = s.doc().unwrap().doc.item(new).unwrap().bounds();
    assert!((nb.y0 - layout.to_spread(designcraft_doc::SpreadRef::Doc(0), at).y).abs() < 1e-6, "{nb:?}");
}

/// Drag a selection handle of item 0 on spread 0 from the edge point `at` by `by` (canvas units).
fn drag_handle(s: &mut Session, at: designcraft_geom::Point, by: designcraft_geom::Vec2, v: ViewInfo) {
    use designcraft_tools::{PointerEvent, PointerKind};
    let p = s.layout().to_canvas(designcraft_doc::SpreadRef::Doc(0), at);
    s.pointer(&PointerEvent::new(PointerKind::Down, p.x, p.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p.x + by.x / 2.0, p.y + by.y / 2.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p.x + by.x, p.y + by.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, p.x + by.x, p.y + by.y), v).unwrap();
}

#[test]
fn text_frame_resize_snaps_to_the_margins() {
    use designcraft_geom::{Point, Vec2};
    for zoom in [1.0, 0.5] {
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        let margin = s.doc().unwrap().doc.spreads[0].pages[0].margin_rect();
        let (x0, y0) = (margin.x0 + 40.0, margin.y0 + 40.0);
        s.execute("frame.create", &json!({"rect": [x0, y0, x0 + 200.0, y0 + 200.0], "content": "text"})).unwrap();
        s.set_tool("selection");
        let v = ViewInfo::at_zoom(zoom);
        let b0 = s.doc().unwrap().doc.spreads[0].items.last().unwrap().bounds();
        // Right handle to 1.5 pt short of the right margin.
        drag_handle(&mut s, Point::new(b0.x1, b0.center().y), Vec2::new(margin.x1 - 1.5 - b0.x1, 0.0), v);
        let b = s.doc().unwrap().doc.spreads[0].items.last().unwrap().bounds();
        assert!((b.x1 - margin.x1).abs() < 1e-6, "zoom {zoom}: right edge {} not on the margin {}", b.x1, margin.x1);
        // Bottom handle to 1.5 pt past the bottom margin.
        drag_handle(&mut s, Point::new(b.center().x, b.y1), Vec2::new(0.0, margin.y1 + 1.5 - b.y1), v);
        let b = s.doc().unwrap().doc.spreads[0].items.last().unwrap().bounds();
        assert!((b.y1 - margin.y1).abs() < 1e-6, "zoom {zoom}: bottom edge {} not on the margin {}", b.y1, margin.y1);
        // Top-left corner handle onto the top and left margins.
        drag_handle(&mut s, Point::new(b.x0, b.y0), Vec2::new(margin.x0 + 1.0 - b.x0, margin.y0 - 1.0 - b.y0), v);
        let b = s.doc().unwrap().doc.spreads[0].items.last().unwrap().bounds();
        assert!((b.x0 - margin.x0).abs() < 1e-6 && (b.y0 - margin.y0).abs() < 1e-6, "zoom {zoom}: corner {b:?} not on the margins {margin:?}");
    }
}

#[test]
fn type_tool_frames_snap_to_the_margins() {
    use designcraft_geom::Point;
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let margin = s.doc().unwrap().doc.spreads[0].pages[0].margin_rect();
    s.set_tool("type");
    let v = ViewInfo::at_zoom(1.0);
    let c = |s: &Session, x: f64, y: f64| s.layout().to_canvas(designcraft_doc::SpreadRef::Doc(0), Point::new(x, y));
    // From 1.5 pt off the top-left margin corner to 1.5 pt off the right margin.
    let a = c(&s, margin.x0 + 1.5, margin.y0 + 1.5);
    let b = c(&s, margin.x1 - 1.5, margin.y0 + 101.5);
    let before = s.doc().unwrap().doc.spreads[0].items.len();
    s.pointer(&PointerEvent::new(PointerKind::Down, a.x, a.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, (a.x + b.x) / 2.0, b.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, b.x, b.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, b.x, b.y), v).unwrap();
    let items = &s.doc().unwrap().doc.spreads[0].items;
    assert_eq!(items.len(), before + 1, "a frame was drawn");
    let r = items.last().unwrap().bounds();
    assert!((r.x0 - margin.x0).abs() < 1e-6 && (r.y0 - margin.y0).abs() < 1e-6, "press point {r:?} vs {margin:?}");
    assert!((r.x1 - margin.x1).abs() < 1e-6, "right edge {} vs {}", r.x1, margin.x1);
}

#[test]
fn preflight_distinguishes_unplaced_stories_and_locates_footnote_overset() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ParaFormat, SpreadRef, Story, StoryId};
    use designcraft_geom::Rect;
    let mut s = session();
    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let layer = doc.default_layer();
    let (host, body) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 20.0, 400.0, 600.0), layer, "Body", ParaFormat::default()).unwrap();
    let (frame, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 5.0, 2.0), layer, "Overflow", ParaFormat::default()).unwrap();
    let item = doc.item(frame).unwrap().clone();
    doc.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != frame);
    let story = doc.story_mut(body).unwrap();
    story.insert_note(4, "Note", ParaFormat::default());
    Arc::make_mut(&mut story.notes[0]).text.insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
    let unplaced = StoryId(doc.alloc());
    doc.stories.insert(unplaced, Arc::new(Story::with_text(unplaced, "Unplaced", ParaFormat::default())));
    doc.check().unwrap();
    let issues = s.execute("preflight.run", &json!({})).unwrap();
    let issues = issues["issues"].as_array().unwrap();
    let overset: Vec<_> = issues.iter().filter(|i| i["kind"] == "overset").collect();
    assert_eq!(overset.len(), 1, "{issues:?}");
    assert_eq!(overset[0]["item"], host.0);
    assert_eq!(overset[0]["page"], 0);
    let unplaced = issues.iter().find(|i| i["kind"] == "unplacedStory").unwrap();
    assert_eq!(unplaced["severity"], "warning");
    assert!(unplaced.get("page").is_none());
}

#[test]
fn preflight_mojikumi_uses_the_same_supported_rules_as_composition() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "中文 A1"})).unwrap();
    let story = s.doc().unwrap().doc.stories.keys().next().unwrap().0;
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 1})).unwrap();
    for (name, unsupported) in [
        ("SimpChineseDefault", false),
        ("LineEndAllOneHalfEmEnum", false),
        ("LineEndAllOneEmEnum", false),
        ("UnknownPreset", true),
        ("Nothing", false),
    ] {
        s.execute("type.para", &json!({"attrs": {"mojikumi": name, "kinsokuType": "KinsokuPushInFirst"}})).unwrap();
        let result = s.execute("preflight.run", &json!({})).unwrap();
        let warnings: Vec<_> = result["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "unsupportedTypography").collect();
        assert_eq!(!warnings.is_empty(), unsupported, "{name}: {warnings:?}");
    }
}

#[test]
fn paragraph_style_edit_persists_attrs_and_rename() {
    let mut s = session();
    let name =
        s.execute("style.paragraph.create", &json!({"name": "Body Copy", "para": {"align": "left"}})).unwrap()["name"].as_str().unwrap().to_string();
    s.execute("style.paragraph.edit", &json!({"name": name, "para": {"align": "center"}})).unwrap();
    {
        let st = s.doc().unwrap();
        let style = st.doc.styles.para(&name).expect("style still exists");
        assert_eq!(style.para.align, Some(designcraft_doc::Align::Center), "edited attribute persisted");
    }
    // Renaming updates the style definition itself, and every place it's referenced.
    s.execute("style.paragraph.edit", &json!({"name": name, "rename": "Body Text"})).unwrap();
    let st = s.doc().unwrap();
    assert!(st.doc.styles.para("Body Text").is_some(), "renamed style exists under the new name");
    assert!(st.doc.styles.para(&name).is_none(), "old name is gone");
}

#[test]
fn paragraph_style_edit_rejects_based_on_cycle() {
    let mut s = session();
    let a = s.execute("style.paragraph.create", &json!({"name": "A"})).unwrap()["name"].as_str().unwrap().to_string();
    let b = s.execute("style.paragraph.create", &json!({"name": "B", "basedOn": a})).unwrap()["name"].as_str().unwrap().to_string();
    let r = s.execute("style.paragraph.edit", &json!({"name": a, "basedOn": b}));
    assert!(r.is_err(), "A based on B based on A must be rejected");
}

#[test]
fn paragraph_style_delete_reassigns_affected_text() {
    let mut s = session();
    let name = s.execute("style.paragraph.create", &json!({"name": "Caption"})).unwrap()["name"].as_str().unwrap().to_string();
    let sid = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Hello, world"})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": name})).unwrap();
    {
        let st = s.doc().unwrap();
        let story = st.doc.stories.get(&designcraft_doc::StoryId(sid)).expect("story exists");
        assert_eq!(story.paras[0].style, name, "style applied before delete");
    }
    s.execute("style.paragraph.delete", &json!({"name": name, "replaceWith": designcraft_doc::BASIC_PARAGRAPH})).unwrap();
    let st = s.doc().unwrap();
    assert!(st.doc.styles.para(&name).is_none(), "deleted style is gone");
    let story = st.doc.stories.get(&designcraft_doc::StoryId(sid)).expect("story exists");
    assert_eq!(story.paras[0].style, designcraft_doc::BASIC_PARAGRAPH, "affected paragraph reassigned to the replacement style");
}

#[test]
fn paragraph_style_delete_rejects_builtin_styles() {
    let mut s = session();
    let r = s.execute("style.paragraph.delete", &json!({"name": designcraft_doc::BASIC_PARAGRAPH}));
    assert!(r.is_err(), "built-in styles can't be deleted");
}

#[test]
fn character_style_edit_persists_attrs_and_rename() {
    let mut s = session();
    let name = s.execute("style.character.create", &json!({"name": "Key Term", "chars": {"fontStyle": "Bold"}})).unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string();
    s.execute("style.character.edit", &json!({"name": name, "chars": {"tracking": 20.0}})).unwrap();
    {
        let st = s.doc().unwrap();
        let style = st.doc.styles.char_style(&name).expect("style still exists");
        assert_eq!(style.chars.tracking, Some(20.0), "edited attribute persisted");
    }
    // Renaming updates the style definition itself, and every place it's referenced.
    s.execute("style.character.edit", &json!({"name": name, "rename": "Emphasis"})).unwrap();
    let st = s.doc().unwrap();
    assert!(st.doc.styles.char_style("Emphasis").is_some(), "renamed style exists under the new name");
    assert!(st.doc.styles.char_style(&name).is_none(), "old name is gone");
}

#[test]
fn character_style_edit_rejects_based_on_cycle() {
    let mut s = session();
    let a = s.execute("style.character.create", &json!({"name": "A"})).unwrap()["name"].as_str().unwrap().to_string();
    let b = s.execute("style.character.create", &json!({"name": "B", "basedOn": a})).unwrap()["name"].as_str().unwrap().to_string();
    let r = s.execute("style.character.edit", &json!({"name": a, "basedOn": b}));
    assert!(r.is_err(), "A based on B based on A must be rejected");
}

#[test]
fn character_style_delete_reassigns_affected_text() {
    let mut s = session();
    let name = s.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Hello, world"})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 5})).unwrap();
    s.execute("style.character.apply", &json!({"name": name})).unwrap();
    {
        let st = s.doc().unwrap();
        let story = st.doc.stories.get(&designcraft_doc::StoryId(sid)).expect("story exists");
        assert_eq!(story.chars[0].format.style, name, "style applied before delete");
    }
    s.execute("style.character.delete", &json!({"name": name, "replaceWith": designcraft_doc::NO_CHAR_STYLE})).unwrap();
    let st = s.doc().unwrap();
    assert!(st.doc.styles.char_style(&name).is_none(), "deleted style is gone");
    let story = st.doc.stories.get(&designcraft_doc::StoryId(sid)).expect("story exists");
    assert_eq!(story.chars[0].format.style, designcraft_doc::NO_CHAR_STYLE, "affected run reassigned to the replacement style");
}

#[test]
fn character_style_delete_rejects_builtin_styles() {
    let mut s = session();
    let r = s.execute("style.character.delete", &json!({"name": designcraft_doc::NO_CHAR_STYLE}));
    assert!(r.is_err(), "built-in styles can't be deleted");
}

#[test]
fn direct_selection_drag_and_arrow_keys_move_placed_content() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, SnapView, ToolKey};
    let mut s = session();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.execute("place.load", &json!({"base64": cmd::base64_encode(&png)})).unwrap();
    s.execute("place.drop", &json!({"frame": f})).unwrap();
    let xfs = |s: &Session| {
        let it = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().clone();
        (it.xf, it.graphic().unwrap().xf.translation())
    };
    let (frame0, g0) = xfs(&s);
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let at = s.layout().to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(150.0, 150.0));
    s.set_tool("directSelection");
    s.pointer(&PointerEvent::new(PointerKind::Down, at.x, at.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, at.x + 20.0, at.y + 10.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, at.x + 30.0, at.y + 10.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, at.x + 30.0, at.y + 10.0), v).unwrap();
    assert!(s.doc().unwrap().selection.content);
    let (frame1, g1) = xfs(&s);
    assert_eq!(frame1, frame0, "the frame stays");
    assert_eq!(g1 - g0, designcraft_geom::Vec2::new(30.0, 10.0));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(xfs(&s).1, g0, "one undo step");
    // Arrow keys nudge the selected content; Shift nudges ten times as far.
    s.set_tool("selection");
    s.tool_key(ToolKey::Right, Mods::default(), v).unwrap();
    s.tool_key(ToolKey::Down, Mods { shift: true, ..Default::default() }, v).unwrap();
    let (frame2, g2) = xfs(&s);
    assert_eq!(frame2, frame0);
    assert_eq!(g2 - g0, designcraft_geom::Vec2::new(1.0, 10.0));
}

#[test]
fn preflight_notes_an_assumed_mojikumi_base_set_without_calling_the_table_unapplied() {
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "中文 A1"})).unwrap();
    let story = s.doc().unwrap().doc.stories.keys().next().unwrap().0;
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    std::sync::Arc::make_mut(&mut d.styles)
        .mojikumi_tables
        .push(designcraft_doc::cjk::MojikumiTable { name: "Baseless".into(), ..Default::default() });
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 1})).unwrap();
    s.execute("type.para", &json!({"attrs": {"mojikumi": "MojikumiTable/Baseless"}})).unwrap();
    let result = s.execute("preflight.run", &json!({})).unwrap();
    let messages: Vec<_> =
        result["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "unsupportedTypography").filter_map(|i| i["message"].as_str()).collect();
    assert!(messages.iter().any(|m| m.contains("Baseless") && m.contains("no base set")), "{messages:?}");
    assert!(!messages.iter().any(|m| m.contains("not applied")), "{messages:?}");
}

#[test]
fn live_corner_gestures_are_one_undo_step_each() {
    use designcraft_geom::corners::CornerShape;
    use designcraft_tools::{Mods, PointerEvent, PointerKind};
    let mut s = session();
    s.execute("frame.create", &json!({"rect": [100, 100, 300, 250], "content": "graphic"})).unwrap();
    let id = s.doc().unwrap().doc.spreads[0].items[0].id;
    s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    let undo = |s: &Session| s.doc().unwrap().history.undo.len();
    let corners = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().corners.corners;
    let before = undo(&s);
    // Click the widget, then drag the top-left diamond 20 pt toward the centre.
    s.pointer(&PointerEvent::new(PointerKind::Down, 300.0, 111.5), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 300.0, 111.5), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, 112.0, 100.0), v).unwrap();
    for x in [116.0, 124.0, 132.0] {
        s.pointer(&PointerEvent::new(PointerKind::Drag, x, 100.0), v).unwrap();
    }
    s.pointer(&PointerEvent::new(PointerKind::Up, 132.0, 100.0), v).unwrap();
    assert_eq!(undo(&s), before + 1);
    assert!(corners(&s).iter().all(|c| c.shape == CornerShape::Rounded && (c.size - 20.0).abs() < 1e-9), "{:?}", corners(&s));
    // Alt-click the top-left diamond, now 20 pt along the edge.
    let alt = Mods { alt: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, 120.0, 100.0).with_mods(alt), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 120.0, 100.0).with_mods(alt), v).unwrap();
    assert_eq!(undo(&s), before + 2);
    assert_eq!(corners(&s)[0].shape, CornerShape::InverseRounded);
    assert_eq!(corners(&s)[1].shape, CornerShape::Rounded);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(corners(&s)[0].shape, CornerShape::Rounded);
    // Malformed per-corner parameters are errors, not silent defaults.
    let c = json!({"shape": "rounded", "size": 5});
    assert!(s.execute("object.cornerOptions", &json!({"corners": [c, c, c]})).is_err());
    assert!(s.execute("object.cornerOptions", &json!({"corners": [c, c, c, {"shape": "rounded", "size": -1}]})).is_err());
    assert!(s.execute("object.cornerOptions", &json!({"corners": "rounded"})).is_err());
}

#[test]
fn alt_arrows_kern_at_the_caret_and_track_a_selection() {
    use designcraft_doc::{Kerning, StoryId};
    use designcraft_tools::{Mods, ToolKey};
    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Hello world"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.set_tool("type");
    let v = ViewInfo::at_zoom(1.0);
    let alt = Mods { alt: true, ..Default::default() };
    let story = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().clone();
    let caret = |s: &mut Session, at: usize| s.execute("text.select", &json!({"story": sid, "anchor": at, "focus": at})).unwrap();
    // Caret between "e" and "l": Alt+Right kerns the pair by the increment; the caret stays.
    caret(&mut s, 2);
    assert!(s.tool_key(ToolKey::Right, alt, v).unwrap());
    assert_eq!(story(&s).format_after(1).over.kerning, Some(Kerning::Manual(20.0)));
    assert_eq!(s.doc().unwrap().selection.text.unwrap().focus, 2);
    s.tool_key(ToolKey::Right, alt, v).unwrap();
    assert_eq!(story(&s).format_after(1).over.kerning, Some(Kerning::Manual(40.0)));
    // One undo step per press.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(story(&s).format_after(1).over.kerning, Some(Kerning::Manual(20.0)));
    // Alt+Cmd (Alt+Ctrl elsewhere) steps five increments.
    caret(&mut s, 4);
    s.tool_key(ToolKey::Left, Mods { cmd: true, ..alt }, v).unwrap();
    assert_eq!(story(&s).format_after(3).over.kerning, Some(Kerning::Manual(-100.0)));
    // The increment is the document's Kerning/Tracking preference.
    s.execute("document.preferences", &json!({"kerningIncrement": 10})).unwrap();
    caret(&mut s, 2);
    s.tool_key(ToolKey::Right, alt, v).unwrap();
    assert_eq!(story(&s).format_after(1).over.kerning, Some(Kerning::Manual(30.0)));
    // A selection: tracking of the selected text.
    s.execute("text.select", &json!({"story": sid, "anchor": 6, "focus": 11})).unwrap();
    s.tool_key(ToolKey::Right, alt, v).unwrap();
    let st = story(&s);
    assert_eq!((st.format_after(6).over.tracking, st.format_after(10).over.tracking), (Some(10.0), Some(10.0)));
    assert_eq!(st.format_after(4).over.tracking, None);
    s.tool_key(ToolKey::Left, Mods { cmd: true, ctrl: true, ..alt }, v).unwrap();
    assert_eq!(story(&s).format_after(8).over.tracking, Some(-40.0));
    // Words: Cmd+Right (Ctrl+Right elsewhere); Alt+Shift+Right extends by a word.
    caret(&mut s, 0);
    s.tool_key(ToolKey::Right, Mods { cmd: true, ..Default::default() }, v).unwrap();
    assert_eq!(s.doc().unwrap().selection.text.unwrap().focus, 5);
    caret(&mut s, 0);
    s.tool_key(ToolKey::Right, Mods { alt: true, shift: true, ..Default::default() }, v).unwrap();
    let t = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((t.anchor, t.focus), (0, 5));
}

#[test]
fn character_style_delete_rejects_missing_unknown_and_self_replacement() {
    let mut s = session();
    let name = s.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    assert!(s.execute("style.character.delete", &json!({"name": ""})).is_err(), "empty name is rejected");
    assert!(s.execute("style.character.delete", &json!({"name": "No Such Style"})).is_err(), "unknown name is rejected");
    assert!(s.execute("style.character.delete", &json!({"name": name, "replaceWith": "No Such Style"})).is_err(), "unknown replaceWith is rejected");
    assert!(s.execute("style.character.delete", &json!({"name": name, "replaceWith": name})).is_err(), "replaceWith can't be the deleted style");
}

#[test]
fn paragraph_style_delete_rejects_missing_unknown_and_self_replacement() {
    let mut s = session();
    let name = s.execute("style.paragraph.create", &json!({"name": "Caption"})).unwrap()["name"].as_str().unwrap().to_string();
    assert!(s.execute("style.paragraph.delete", &json!({"name": ""})).is_err(), "empty name is rejected");
    assert!(s.execute("style.paragraph.delete", &json!({"name": "No Such Style"})).is_err(), "unknown name is rejected");
    assert!(s.execute("style.paragraph.delete", &json!({"name": name, "replaceWith": "No Such Style"})).is_err(), "unknown replaceWith is rejected");
    assert!(s.execute("style.paragraph.delete", &json!({"name": name, "replaceWith": name})).is_err(), "replaceWith can't be the deleted style");
}

#[test]
fn deleting_a_style_never_leaves_its_replacement_based_on_itself() {
    let mut s = session();
    let para = |s: &Session, n: &str| s.doc().unwrap().doc.styles.para(n).unwrap().based_on.clone();
    s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Sub", "basedOn": "Head"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Minor", "basedOn": "Sub"})).unwrap();
    // Minor is based on Sub; deleting Sub in favour of Minor gives Minor Sub's parent.
    s.execute("style.paragraph.delete", &json!({"name": "Sub", "replaceWith": "Minor"})).unwrap();
    assert_eq!(para(&s, "Minor").as_deref(), Some("Head"));
    s.execute("style.character.create", &json!({"name": "Strong"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Stronger", "basedOn": "Strong"})).unwrap();
    s.execute("style.character.delete", &json!({"name": "Strong", "replaceWith": "Stronger"})).unwrap();
    let based = s.doc().unwrap().doc.styles.character.iter().find(|c| c.name == "Stronger").unwrap().based_on.clone();
    assert_ne!(based.as_deref(), Some("Stronger"));
}

#[test]
fn character_style_delete_reassigns_every_kind_of_reference() {
    let mut s = session();
    let name = s.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    let repl = s.execute("style.character.create", &json!({"name": "Emphasis"})).unwrap()["name"].as_str().unwrap().to_string();
    // Another character style's basedOn.
    let based = s.execute("style.character.create", &json!({"name": "Strong", "basedOn": name})).unwrap()["name"].as_str().unwrap().to_string();
    // A paragraph style's nested, nested line, GREP and drop cap styles, and the footnote reference style.
    s.execute(
        "style.paragraph.create",
        &json!({"name": "Body", "para": {
            "nestedStyles": [{"style": name, "through": true, "count": 1, "until": {"kind": "words"}}],
            "grepStyles": [{"style": name, "pattern": "x"}],
            "nestedLineStyles": [{"style": name, "lines": 1}],
            "dropCapStyle": name}}),
    )
    .unwrap();
    s.execute("footnote.options", &json!({"refCharStyle": name})).unwrap();
    s.execute("style.character.delete", &json!({"name": name, "replaceWith": repl})).unwrap();
    let st = s.doc().unwrap();
    assert!(st.doc.styles.char_style(&name).is_none(), "deleted style is gone");
    assert_eq!(st.doc.styles.char_style(&based).unwrap().based_on.as_deref(), Some(repl.as_str()), "basedOn redirected");
    let body = st.doc.styles.para("Body").unwrap();
    assert_eq!(body.para.nested_styles.as_ref().unwrap()[0].style, repl, "nested style redirected");
    assert_eq!(body.para.nested_line_styles.as_ref().unwrap()[0].style, repl, "nested line style redirected");
    assert_eq!(body.para.grep_styles.as_ref().unwrap()[0].style, repl, "grep style redirected");
    assert_eq!(body.para.drop_cap_style.as_deref(), Some(repl.as_str()), "drop cap style redirected");
    assert_eq!(st.doc.footnote_options.ref_char_style, repl, "footnote reference style redirected");
}

#[test]
fn page_tool_selects_a_page_and_its_handles_preview_or_resize_it() {
    use designcraft_tools::{CanvasLayout, Mods, PointerEvent, PointerKind};
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 612, "height": 792, "facingPages": false})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [400, 100, 500, 200]})).unwrap()["id"].as_u64().unwrap();
    let frame = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
    let width = |s: &Session| s.doc().unwrap().doc.spreads[0].pages[0].width;
    // The page on the canvas (a single page is centred on the spine).
    let page = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        CanvasLayout::new(d, false).page_rect(d, 0).unwrap()
    };
    s.set_tool("page");
    let v = ViewInfo::at_zoom(1.0);
    let ev = |kind, x: f64, y: f64, alt: bool| PointerEvent { mods: Mods { alt, ..Default::default() }, ..PointerEvent::new(kind, x, y) };
    let drag = |s: &mut Session, from: (f64, f64), by: f64, alt: bool, check: &dyn Fn(&Session)| {
        s.pointer(&ev(PointerKind::Down, from.0, from.1, alt), v).unwrap();
        s.pointer(&ev(PointerKind::Drag, from.0 + by, from.1, alt), v).unwrap();
        check(s);
        s.pointer(&ev(PointerKind::Up, from.0 + by, from.1, alt), v).unwrap();
    };
    // A click selects the page.
    let c = page(&s).center();
    s.pointer(&ev(PointerKind::Down, c.x, c.y, false), v).unwrap();
    s.pointer(&ev(PointerKind::Up, c.x, c.y, false), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.page, Some(0));
    // A plain drag of the right handle previews the page's liquid rule and springs back.
    s.execute("liquid.pageRule", &json!({"rule": "scale"})).unwrap();
    let undo = s.doc().unwrap().history.undo.len();
    let r = page(&s);
    drag(&mut s, (r.x1, r.center().y), 612.0, false, &|s| {
        assert_eq!(width(s), 1224.0, "previewed");
        // Scale keeps proportions: only wider, so the frame is centred on the wider page.
        assert_eq!(frame(s).x0, 706.0, "the Scale rule in the preview: {:?}", frame(s));
    });
    assert_eq!((width(&s), frame(&s)), (612.0, designcraft_geom::Rect::new(400.0, 100.0, 500.0, 200.0)), "sprung back");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo, "nothing to undo");
    // Alt-drag resizes; with the rule off the frame stays where it is.
    s.execute("liquid.pageRule", &json!({"rule": "off"})).unwrap();
    let r = page(&s);
    drag(&mut s, (r.x1, r.center().y), 100.0, true, &|_| {});
    assert_eq!(width(&s), 712.0);
    assert_eq!(frame(&s).x0, 400.0);
    // The left handle grows the page to the left: the frame keeps its place by the right edge.
    let r = page(&s);
    drag(&mut s, (r.x0, r.center().y), -100.0, true, &|_| {});
    let pg = s.doc().unwrap().doc.spreads[0].pages[0].clone();
    assert_eq!(pg.width, 812.0);
    assert_eq!(frame(&s).x0 - pg.x, 500.0, "100 pt further from the page's left edge");
    // A click on the pasteboard deselects the page.
    let r = page(&s);
    s.pointer(&ev(PointerKind::Down, r.x0 - 200.0, r.center().y, false), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.page, None);
}

#[test]
fn page_size_keeps_objects_by_its_anchor() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 400, "facingPages": false})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let frame = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
    // Bottom-right stays put: 100 wider and 50 taller moves the frame 100 right and 50 down.
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 500, "height": 450, "anchor": 8})).unwrap();
    assert_eq!(frame(&s), designcraft_geom::Rect::new(200.0, 150.0, 300.0, 250.0));
    // The centre: half of it.
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 700, "height": 450, "anchor": 4})).unwrap();
    assert_eq!(frame(&s).x0, 300.0);
    assert!(s.execute("layout.pageSize", &json!({"pages": [1], "width": 700, "anchor": 9})).is_err());
    assert!(s.execute("layout.selectPage", &json!({"page": 2})).is_err());
    assert_eq!(s.execute("layout.selectPage", &json!({"page": 1})).unwrap()["page"], 1);
}

#[test]
fn controlled_by_parent_takes_the_parent_pages_rule() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 400, "facingPages": false})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let frame = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
    // The page follows its parent; the parent page re-centres.
    s.execute("liquid.pageRule", &json!({"rule": "controlledByParent", "pages": [1]})).unwrap();
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.parents[0]).pages[0].liquid = designcraft_doc::LiquidRule::ReCenter;
        Ok(())
    })
    .unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 600})).unwrap();
    assert_eq!(frame(&s).x0, 200.0, "re-centred: {:?}", frame(&s));
    // Without a parent (or a parent that's also controlled by its parent) nothing moves.
    s.execute("layout.pages.applyParent", &json!({"pages": [0], "parent": null})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 800})).unwrap();
    assert_eq!(frame(&s).x0, 200.0);
    // Show Parent Page Overlay is a page option.
    s.execute("layout.pageOptions", &json!({"pages": [1], "showParentOverlay": true})).unwrap();
    assert!(s.doc().unwrap().doc.spreads[0].pages[0].show_parent_overlay);
    assert!(s.execute("layout.pageOptions", &json!({"pages": [2], "showParentOverlay": true})).is_err());
}

#[test]
fn page_tool_pins_and_locks_objects_on_object_based_pages() {
    use designcraft_tools::{CanvasLayout, Mods, PointerEvent, PointerKind};
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 612, "height": 792, "facingPages": false})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [256, 72, 356, 132]})).unwrap()["id"].as_u64().unwrap();
    s.execute("liquid.pageRule", &json!({"rule": "objectBased"})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.set_tool("page");
    let v = ViewInfo::at_zoom(1.0);
    let ev =
        |kind, p: designcraft_geom::Point, alt: bool| PointerEvent { mods: Mods { alt, ..Default::default() }, ..PointerEvent::new(kind, p.x, p.y) };
    let canvas = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let l = CanvasLayout::new(d, false);
        (
            l.page_rect(d, 0).unwrap(),
            l.xf(designcraft_doc::SpreadRef::Doc(0)).transform_rect_bbox(d.item(designcraft_doc::ItemId(id)).unwrap().bounds()),
        )
    };
    let click = |s: &mut Session, p: designcraft_geom::Point| {
        s.pointer(&ev(PointerKind::Down, p, false), v).unwrap();
        s.pointer(&ev(PointerKind::Up, p, false), v).unwrap();
    };
    let liquid = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().liquid;
    // A click on the object selects it with its page; its pins and locks show.
    let (_, o) = canvas(&s);
    click(&mut s, o.center());
    let sel = s.doc().unwrap().selection.clone();
    assert_eq!((sel.page, sel.items.clone()), (Some(0), vec![designcraft_doc::ItemId(id)]));
    assert!(
        s.overlays(v)
            .iter()
            .any(|o| matches!(o, designcraft_tools::Overlay::LiquidPins { pins: [false, false, false, false], resize: [true, true], .. }))
    );
    // The right pin (14 px outside the right edge) and the width lock (10 px right of the centre).
    click(&mut s, designcraft_geom::Point::new(o.x1 + 14.0, o.center().y));
    click(&mut s, designcraft_geom::Point::new(o.center().x + 10.0, o.center().y));
    let l = liquid(&s).unwrap();
    assert!(l.pin_right && !l.resize_width && l.resize_height && !l.pin_left, "{l:?}");
    // Alt-drag the page 100 pt wider: the pinned, width-locked frame keeps its size by the right edge.
    let (p, _) = canvas(&s);
    let right = designcraft_geom::Point::new(p.x1, p.center().y);
    s.pointer(&ev(PointerKind::Down, right, true), v).unwrap();
    s.pointer(&ev(PointerKind::Drag, right + designcraft_geom::Vec2::new(100.0, 0.0), true), v).unwrap();
    s.pointer(&ev(PointerKind::Up, right + designcraft_geom::Vec2::new(100.0, 0.0), true), v).unwrap();
    let d = &s.doc().unwrap().doc;
    let (pg, b) = (&d.spreads[0].pages[0], d.item(designcraft_doc::ItemId(id)).unwrap().bounds());
    assert_eq!(pg.width, 712.0);
    assert!((b.width() - 100.0).abs() < 1e-6 && (pg.x + pg.width - b.x1 - 256.0).abs() < 1e-6, "{b:?}");
    // Hovering a pin shows its tooltip.
    let (_, o) = canvas(&s);
    s.pointer(&ev(PointerKind::Move, designcraft_geom::Point::new(o.x1 + 14.0, o.center().y), false), v).unwrap();
    assert!(s.overlays(v).iter().any(|o| matches!(o, designcraft_tools::Overlay::Tip { text, .. } if text.starts_with("Object is pinned"))));
}

#[test]
fn duplicating_a_page_to_an_index_is_one_undo_step() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"facingPages": false})).unwrap();
    s.execute("layout.pages.insert", &json!({"count": 2})).unwrap();
    for (page, width) in [(1, 300), (2, 400), (3, 500)] {
        s.execute("layout.pageSize", &json!({"pages": [page], "width": width, "height": 600})).unwrap();
    }
    let widths = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        (0..d.page_count()).map(|i| d.page_loc(i).map(|(si, pi)| d.spreads[si].pages[pi].width)).collect::<Option<Vec<_>>>().unwrap()
    };
    // Backwards: the last page copied to the front.
    let r = s.execute("layout.pages.duplicateSpread", &json!({"spread": 2, "to": 0})).unwrap();
    assert_eq!(r["page"], 0);
    assert_eq!(widths(&s), [500.0, 300.0, 400.0, 500.0]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(widths(&s), [300.0, 400.0, 500.0]);
    // Forwards: the first page copied to the end.
    s.execute("layout.pages.duplicateSpread", &json!({"spread": 0, "to": 3})).unwrap();
    assert_eq!(widths(&s), [300.0, 400.0, 500.0, 300.0]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(widths(&s), [300.0, 400.0, 500.0]);
    // Past the end: refused, nothing changes.
    assert!(s.execute("layout.pages.duplicateSpread", &json!({"spread": 0, "to": 4})).is_err());
    assert_eq!(widths(&s), [300.0, 400.0, 500.0]);
}

#[test]
fn duplicating_a_page_keeps_its_own_size_rule_guides_and_objects() {
    // Chris Cicchino's Page Tool video (2:06): the letterhead page is duplicated, then resized.
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 252, "height": 144, "facingPages": false})).unwrap();
    s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [2], "width": 612, "height": 792})).unwrap();
    s.execute("liquid.pageRule", &json!({"rule": "scale", "pages": [2]})).unwrap();
    s.execute("guide.add", &json!({"spread": 1, "page": 0, "orientation": "vertical", "position": 300})).unwrap();
    s.execute("frame.create", &json!({"spread": 1, "rect": [100, 100, 200, 200]})).unwrap();
    let r = s.execute("layout.pages.duplicateSpread", &json!({"spread": 1})).unwrap();
    assert_eq!(r["page"], 2);
    let d = s.doc().unwrap().doc.clone();
    let (si, pi) = d.page_loc(2).unwrap();
    let pg = &d.spreads[si].pages[pi];
    assert_eq!((pg.width, pg.height, pg.liquid), (612.0, 792.0, designcraft_doc::LiquidRule::Scale));
    assert_eq!(pg.guides.len(), 1);
    assert_eq!(d.spreads[si].items.len(), 1);
    // At the end of the document (the New Page button): the business card, not the last page's size.
    let r = s.execute("layout.pages.duplicateSpread", &json!({"spread": 0, "atEnd": true})).unwrap();
    assert_eq!(r["page"], 3);
    let d = s.doc().unwrap().doc.clone();
    let (si, pi) = d.page_loc(3).unwrap();
    assert_eq!((d.spreads[si].pages[pi].width, d.spreads[si].pages[pi].height), (252.0, 144.0));
}

#[test]
fn the_type_tool_draws_a_text_frame_over_a_locked_frame() {
    // Adobe's "Set up a modern magazine layout" (4:03): with the page frame locked (Cmd+L), the
    // Type tool draws text frames on top of it; the locked frame stays an empty frame.
    use designcraft_tools::{PointerEvent, PointerKind, SnapView};
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 612, "height": 792, "facingPages": false})).unwrap();
    let big = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.stroke", &json!({"ids": [big], "swatch": "[Black]", "weight": 6})).unwrap();
    s.execute("object.lock", &json!({"ids": [big]})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.set_tool("type");
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let (a, b) = (at(100.0, 100.0), at(300.0, 200.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, a.x, a.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 200.0 + a.x - 100.0, a.y + 50.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, b.x, b.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, b.x, b.y), v).unwrap();
    let d = &s.doc().unwrap().doc;
    let it = d.item(designcraft_doc::ItemId(big)).unwrap();
    assert!(matches!(it.content, designcraft_doc::Content::Unassigned), "the locked frame stays empty");
    let frames: Vec<_> = d.spreads[0].items.iter().filter(|i| i.is_text_frame()).collect();
    assert_eq!(frames.len(), 1, "a new text frame");
    let r = frames[0].bounds();
    assert!((r.x0 - 100.0).abs() < 1e-6 && (r.y1 - 200.0).abs() < 1e-6, "{r:?}");
    // The engine refuses to turn a locked empty frame into a text frame.
    assert!(s.execute("text.placeCaret", &json!({"frame": big, "point": [300, 400]})).is_err());
    // Unlocked, a press inside converts it, as before.
    s.execute("object.unlockAll", &json!({})).unwrap();
    s.execute("text.placeCaret", &json!({"frame": big, "point": [300, 400]})).unwrap();
    assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(big)).unwrap().is_text_frame());
}

/// A line is set when its baseline fits in the frame; its descenders may hang below the frame, as
/// in InDesign. A 103 pt heading in a 78.5 pt frame (Cap Height first baseline) was overset.
#[test]
fn a_line_fits_when_its_baseline_does() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let overset = |s: &mut Session, height: f64| {
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 400, 36.0 + height], "content": "text", "text": "Gyp"})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [r["id"]], "firstBaseline": "capHeight", "inset": 0})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 3})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 103}})).unwrap();
        let st = s.execute("story.get", &json!({"story": r["story"]})).unwrap();
        !st["overset"].is_null()
    };
    // Cap height of the default font at 103 pt is about 70 pt: the baseline fits in 78.5 pt, the
    // descent (about 25 pt more) doesn't.
    assert!(!overset(&mut s, 78.5), "the line is set; its descenders hang below the frame");
    assert!(overset(&mut s, 50.0), "a baseline below the frame still oversets the line");
}

/// Clear Overrides puts a text frame's story back in its object style's paragraph style, as
/// applying the style does; and a style's feather choke is kept to 0–100 %, as IDML reads it.
#[test]
fn object_style_clear_overrides_restores_the_paragraph_style_and_choke_is_clamped() {
    let mut s = session();
    s.execute("style.paragraph.create", &json!({"name": "Caption"})).unwrap();
    s.execute("style.object.create", &json!({"name": "Captioned", "fromSelection": false, "paragraphStyle": "Caption"})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "One\nTwo"})).unwrap();
    let (id, sid) = (f["id"].as_u64().unwrap(), designcraft_doc::StoryId(f["story"].as_u64().unwrap()));
    s.execute("style.object.apply", &json!({"name": "Captioned", "ids": [id]})).unwrap();
    let styles = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>();
    assert_eq!(styles(&s), ["Caption", "Caption"]);
    {
        let doc = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let st = std::sync::Arc::make_mut(doc.stories.get_mut(&sid).unwrap());
        st.paras[1].style = designcraft_doc::BASIC_PARAGRAPH.into();
    }
    let r = s.execute("style.object.clearOverrides", &json!({"ids": [id]})).unwrap();
    assert_eq!(r["changed"], 1);
    assert_eq!(styles(&s), ["Caption", "Caption"]);
    let r = s.execute("style.object.clearOverrides", &json!({"ids": [id]})).unwrap();
    assert_eq!(r["changed"], 0, "nothing left to clear");

    s.execute("style.object.create", &json!({"name": "Soft", "fromSelection": false, "effects": {"feather": 4, "featherOptions": {"choke": 150}}}))
        .unwrap();
    let fx = s.doc().unwrap().doc.styles.object_style("Soft").unwrap().effects.clone().unwrap();
    assert_eq!(fx.feather_options.choke, 100.0);
}

#[test]
fn free_transform_scales_with_contents_rotates_reflects_shears_and_moves() {
    // The Free Transform tool as InDesign documents it (and Chris Nielsen's "The Adobe InDesign
    // Toolbox", 13:23–13:48): inside the box it moves, a handle scales (contents too; Shift keeps
    // proportions, Alt from the centre), past the opposite edge it reflects, outside the box it
    // rotates (Shift: 45° steps), and Cmd during a side handle's drag shears (Alt+Cmd: from the centre; a corner handle scales).
    use designcraft_tools::{Mods, PointerEvent, PointerKind, SnapView};
    let mut s = session();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.execute("place.load", &json!({"base64": cmd::base64_encode(&png)})).unwrap();
    s.execute("place.drop", &json!({"frame": f})).unwrap();
    s.execute("selection.set", &json!({"ids": [f]})).unwrap();
    let item = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().clone();
    // The frame's corners on the spread, and the picture's width there.
    let corners = |s: &Session| {
        let it = item(s);
        it.path.subpaths[0].anchors.iter().map(|a| it.xf * a.p).collect::<Vec<_>>()
    };
    let graphic_w = |it: &designcraft_doc::Item| (it.xf * it.graphic().unwrap().xf).as_coeffs()[0];
    let w0 = graphic_w(&item(&s));
    s.set_tool("freeTransform");
    assert_eq!(s.tool_id(), "freeTransform");
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let drag = |s: &mut Session, a: designcraft_geom::Point, b: designcraft_geom::Point, mods: Mods| {
        s.pointer(&PointerEvent::new(PointerKind::Down, a.x, a.y).with_mods(mods), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, (a.x + b.x) / 2.0, (a.y + b.y) / 2.0).with_mods(mods), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, b.x, b.y).with_mods(mods), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, b.x, b.y).with_mods(mods), v).unwrap();
    };
    let none = Mods::default();
    let near = |a: designcraft_geom::Point, x: f64, y: f64| (a.x - x).abs() < 1e-6 && (a.y - y).abs() < 1e-6;
    // Scale: the right handle to x = 400, half as wide again, the picture with it.
    drag(&mut s, at(300.0, 200.0), at(400.0, 200.0), none);
    let it = item(&s);
    assert!((it.bounds().width() - 300.0).abs() < 1e-6, "{:?}", it.bounds());
    assert!((graphic_w(&it) / w0 - 1.5).abs() < 1e-6, "the graphic scales with its frame: {w0} → {}", graphic_w(&it));
    s.execute("edit.undo", &json!({})).unwrap();
    // Reflect: the right handle dragged past the left edge, to x = 0.
    drag(&mut s, at(300.0, 200.0), at(0.0, 200.0), none);
    let it = item(&s);
    assert!((it.bounds().x0 - 0.0).abs() < 1e-6 && (it.bounds().x1 - 100.0).abs() < 1e-6, "{:?}", it.bounds());
    assert!(corners(&s)[0].x > corners(&s)[1].x, "the frame reflects: {:?}", corners(&s));
    assert!(graphic_w(&it) < 0.0, "the graphic reflects: {:?}", it.xf);
    s.execute("edit.undo", &json!({})).unwrap();
    // Rotate: just outside the top-right corner; Shift keeps to 45° steps.
    drag(&mut s, at(308.0, 92.0), at(330.0, 160.0), none);
    assert!(item(&s).xf.as_coeffs()[1].abs() > 1e-3, "rotated: {:?}", item(&s).xf);
    s.execute("edit.undo", &json!({})).unwrap();
    drag(&mut s, at(308.0, 92.0), at(330.0, 160.0), Mods { shift: true, ..none });
    let [a, b, ..] = item(&s).xf.as_coeffs();
    let angle = b.atan2(a).to_degrees().abs();
    assert!(angle > 1e-3 && (angle % 45.0) < 1e-6, "a nonzero 45° step: {:?}", item(&s).xf);
    s.execute("edit.undo", &json!({})).unwrap();
    // Shear: Cmd on the top handle slides the top edge, the bottom one stays.
    drag(&mut s, at(200.0, 100.0), at(300.0, 100.0), Mods { cmd: true, ..none });
    let c = corners(&s);
    assert!(near(c[0], 200.0, 100.0) && near(c[1], 400.0, 100.0), "the top edge moved 100: {c:?}");
    assert!(near(c[2], 300.0, 300.0) && near(c[3], 100.0, 300.0), "the bottom edge stayed: {c:?}");
    s.execute("edit.undo", &json!({})).unwrap();
    // A press off the handle's centre must not add that offset to the shear.
    drag(&mut s, at(203.0, 100.0), at(303.0, 100.0), Mods { cmd: true, ..none });
    let c = corners(&s);
    assert!(near(c[0], 200.0, 100.0) && near(c[1], 400.0, 100.0), "the pointer moved 100, not 103: {c:?}");
    assert!(near(c[2], 300.0, 300.0) && near(c[3], 100.0, 300.0), "the bottom edge stayed: {c:?}");
    s.execute("edit.undo", &json!({})).unwrap();
    // Alt+Cmd on the right handle: from the centre, both sides slide.
    drag(&mut s, at(300.0, 200.0), at(300.0, 250.0), Mods { cmd: true, alt: true, ..none });
    let c = corners(&s);
    assert!(near(c[1], 300.0, 150.0) && near(c[0], 100.0, 50.0), "right side down 50, left side up 50: {c:?}");
    s.execute("edit.undo", &json!({})).unwrap();
    // Move: inside the box.
    drag(&mut s, at(200.0, 200.0), at(200.0, 250.0), none);
    assert!(near(corners(&s)[0], 100.0, 150.0), "{:?}", corners(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(near(corners(&s)[0], 100.0, 100.0) && (item(&s).bounds().width() - 200.0).abs() < 1e-6, "every gesture undoes in one step");
    // A turned frame scales along its own axes, the picture with it.
    s.execute("transform.rotate", &json!({"ids": [f], "angle": 30})).unwrap();
    let spread_graphic_w = |s: &Session| {
        let it = item(s);
        let [a, b, ..] = (it.xf * it.graphic().unwrap().xf).as_coeffs();
        a.hypot(b)
    };
    let (turned, g0) = (item(&s).xf, spread_graphic_w(&s));
    let from = turned * designcraft_geom::Point::new(300.0, 200.0);
    let to = turned * designcraft_geom::Point::new(400.0, 200.0);
    drag(&mut s, at(from.x, from.y), at(to.x, to.y), none);
    assert!(spread_graphic_w(&s) > g0 * 1.2, "the picture in a turned frame scales with it: {g0} → {}", spread_graphic_w(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    // Cmd on its top handle shears along its own axes: the top edge slides, the bottom one stays.
    let own = |x: f64, y: f64| turned * designcraft_geom::Point::new(x, y);
    let (grab, drop) = (own(200.0, 100.0), own(300.0, 100.0));
    drag(&mut s, at(grab.x, grab.y), at(drop.x, drop.y), Mods { cmd: true, ..none });
    let c = corners(&s);
    let at_spread = |a: designcraft_geom::Point, b: designcraft_geom::Point| (a - b).hypot() < 1e-6;
    assert!(at_spread(c[0], own(200.0, 100.0)) && at_spread(c[1], own(400.0, 100.0)), "the top edge slid along its own axis: {c:?}");
    assert!(at_spread(c[2], own(300.0, 300.0)) && at_spread(c[3], own(100.0, 300.0)), "the bottom edge stayed: {c:?}");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    // The picture selected (Direct Selection), then Free Transform: the frame's handles work.
    s.set_tool("directSelection");
    s.execute("selection.set", &json!({"ids": [f], "content": true})).unwrap();
    s.set_tool("freeTransform");
    assert!(!s.doc().unwrap().selection.content, "Free Transform works on the frame");
    drag(&mut s, at(300.0, 200.0), at(400.0, 200.0), none);
    assert!((item(&s).bounds().width() - 300.0).abs() < 1e-6, "{:?}", item(&s).bounds());
    s.execute("edit.undo", &json!({})).unwrap();
    // A double click on the frame keeps the frame selected.
    s.pointer(&PointerEvent::new(PointerKind::Down, at(200.0, 200.0).x, at(200.0, 200.0).y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, at(200.0, 200.0).x, at(200.0, 200.0).y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, at(200.0, 200.0).x, at(200.0, 200.0).y).with_clicks(2), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, at(200.0, 200.0).x, at(200.0, 200.0).y), v).unwrap();
    assert!(!s.doc().unwrap().selection.content);
}

#[test]
fn free_transform_shear_repeats_about_the_reference_point_and_is_named_for_what_it_commits() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, SnapView};
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [500, 400, 700, 600]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    s.set_tool("freeTransform");
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let cmd = Mods { cmd: true, ..Mods::default() };
    let (top, moved) = (at(200.0, 100.0), at(300.0, 100.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, top.x, top.y).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, moved.x, moved.y).with_mods(cmd), v).unwrap();
    // Cmd released mid-drag: the gesture ends as a resize, not a shear.
    let (x, y) = (moved.x, moved.y - 20.0);
    s.pointer(&PointerEvent::new(PointerKind::Drag, x, y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, x, y), v).unwrap();
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    assert!(s.execute("transform.again", &json!({})).is_err(), "a resize is not a transform to repeat");
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    assert_eq!(s.execute("edit.undo", &json!({})).unwrap()["undone"], "Resize");

    // A shear drag: undo is named for it, and Transform Again shears the next selection about its
    // own bottom middle, not about the point the drag used.
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, top.x, top.y).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, moved.x, moved.y).with_mods(cmd), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, moved.x, moved.y).with_mods(cmd), v).unwrap();
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    let before = s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().bounds();
    s.execute("transform.again", &json!({})).unwrap();
    let after = s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().bounds();
    assert!((after.y1 - before.y1).abs() < 1e-6 && (after.y0 - before.y0).abs() < 1e-6, "the shear keeps its height");
    // The bottom edge stays where it was (the shear is about this frame's own bottom middle) and
    // the top edge slides right.
    assert!((after.x0 - before.x0).abs() < 1e-6, "the bottom edge stayed: {before:?} → {after:?}");
    assert!(after.x1 > before.x1 + 1.0, "the top edge slid: {before:?} → {after:?}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("edit.undo", &json!({})).unwrap()["undone"], "Shear");
}

#[test]
fn transform_again_repeats_an_own_axis_shear_along_the_turned_frames_own_axes() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
    for id in [a, b] {
        s.execute("transform.rotate", &json!({"ids": [id], "angle": 30})).unwrap();
    }
    let xf = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().xf.as_coeffs();
    assert_eq!(xf(&s, a), xf(&s, b));
    let inner = s.doc().unwrap().doc.item(designcraft_doc::ItemId(a)).unwrap().inner_bounds();
    // The drag: a turned frame's top handle, shearing along its own axes about its bottom middle.
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    s.execute(
        "transform.shear",
        &json!({"ids": [a], "angle": 14.0, "axis": "horizontal", "origin": [inner.center().x, inner.y1], "ref": 7, "own": true}),
    )
    .unwrap();
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    s.execute("transform.again", &json!({})).unwrap();
    let (xa, xb) = (xf(&s, a), xf(&s, b));
    assert!(xa.iter().zip(xb).all(|(p, q)| (p - q).abs() < 1e-9), "the repeat shears as the drag did: {xa:?} vs {xb:?}");
}

#[test]
fn undo_and_redo_keep_free_transform_on_the_frame() {
    let mut s = session();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.set_tool("directSelection");
    s.execute("selection.set", &json!({"ids": [f], "content": true})).unwrap();
    s.execute("transform.move", &json!({"ids": [f], "dx": 10, "dy": 0})).unwrap();
    s.set_tool("freeTransform");
    assert!(!s.doc().unwrap().selection.content);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().selection.content, "undo restores a selection with the graphic selected");
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().selection.content);
}

#[test]
fn undo_keeps_a_text_selection_from_leaving_free_transform_without_handles() {
    let mut s = session();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "text", "text": "Hello"})).unwrap();
    let (id, sid) = (f["id"].as_u64().unwrap(), f["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid, "anchor": 1, "focus": 3})).unwrap();
    s.execute("type.char", &json!({"attrs": {"size": 20}})).unwrap();
    s.set_tool("freeTransform");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.redo", &json!({})).unwrap();
    let sel = &s.doc().unwrap().selection;
    assert!(sel.text.is_none() && sel.items.iter().any(|i| i.0 == id), "the frame is selected, not the text: {sel:?}");
}

#[test]
fn free_transform_moves_path_text_frame_without_editing_its_brackets() {
    use designcraft_tools::{Overlay, PointerEvent, PointerKind, SnapView};
    let mut s = session();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("type.onPath", &json!({"id": f, "text": "Path text", "start": 50})).unwrap();
    s.execute("selection.set", &json!({"ids": [f]})).unwrap();
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    s.set_tool("selection");
    assert!(s.overlays(v).iter().any(|o| matches!(o, Overlay::Line { .. })), "Selection exposes path brackets");
    s.set_tool("freeTransform");
    assert!(!s.overlays(v).iter().any(|o| matches!(o, Overlay::Line { .. })), "Free Transform hides path brackets");
    let layout = s.layout();
    let at = |x| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, 100.0));
    let a = at(150.0);
    let b = at(180.0);
    let undo = s.doc().unwrap().history.undo.len();
    for (kind, p) in [(PointerKind::Down, a), (PointerKind::Drag, b), (PointerKind::Up, b)] {
        s.pointer(&PointerEvent::new(kind, p.x, p.y), v).unwrap();
    }
    let item = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap();
    assert!((item.bounds().x0 - 130.0).abs() < 1e-6, "the frame moved: {:?}", item.bounds());
    let designcraft_doc::Content::Text(tf) = &item.content else { panic!("text frame") };
    assert_eq!(tf.options.path.as_ref().unwrap().start, 50.0, "the text start stays unchanged");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().bounds().x0, 100.0);
}

#[test]
fn free_transform_moves_at_the_selection_corner_widget_without_editing_corners() {
    use designcraft_tools::{Overlay, PointerEvent, PointerKind, SnapView};
    let mut s = session();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [f]})).unwrap();
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    s.set_tool("selection");
    let widget = s.overlays(v).into_iter().find_map(|o| if let Overlay::LiveCornerWidget(p) = o { Some(p) } else { None }).unwrap();
    s.set_tool("freeTransform");
    assert!(!s.overlays(v).iter().any(|o| matches!(o, Overlay::LiveCornerWidget(_) | Overlay::LiveCornerDiamond(_))));
    let before = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().clone();
    let end = widget + designcraft_geom::Vec2::new(20.0, 20.0);
    for (kind, p) in [(PointerKind::Down, widget), (PointerKind::Drag, end), (PointerKind::Up, end)] {
        s.pointer(&PointerEvent::new(kind, p.x, p.y), v).unwrap();
    }
    let item = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap();
    assert_eq!(item.corners, before.corners);
    assert_eq!(item.bounds().origin(), before.bounds().origin() + designcraft_geom::Vec2::new(20.0, 20.0));
}

#[test]
fn parent_resize_tool_previews_cancels_commits_and_undoes_on_the_selected_spread() {
    use designcraft_tools::{Mods, Overlay, PointerEvent, PointerKind};
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":400,"height":600,"pages":3,"facingPages":true})).unwrap();
    s.execute("layout.parents.new", &json!({"prefix":"B"})).unwrap();
    s.execute("layout.parents.edit", &json!({"on":true})).unwrap();
    s.set_tool("page");
    let v = ViewInfo::at_zoom(1.0);
    let before = s.doc().unwrap().doc.clone();
    for si in 0..2 {
        for pi in 0..2 {
            let sr = designcraft_doc::SpreadRef::Parent(si);
            let rect = |s: &Session| s.layout().spread_page_rect(&s.doc().unwrap().doc, sr, pi).unwrap();
            let c = rect(&s).center();
            s.pointer(&PointerEvent::new(PointerKind::Down, c.x, c.y), v).unwrap();
            s.pointer(&PointerEvent::new(PointerKind::Up, c.x, c.y), v).unwrap();
            assert_eq!(s.doc().unwrap().selection.parent_page, Some((before.parents[si].id, pi)));
            assert_eq!(s.doc().unwrap().selection.page, None);
            assert!(s.overlays(v).iter().any(|o| matches!(o,Overlay::PageHandles(r) if *r==rect(&s))));
            for alt in [false, true] {
                let original = s.doc().unwrap().doc.clone();
                let undo = s.doc().unwrap().history.undo.len();
                let r = rect(&s);
                let p = designcraft_geom::Point::new(r.x1, r.center().y);
                let ev = |kind, x| PointerEvent::new(kind, x, p.y).with_mods(Mods { alt, ..Default::default() });
                s.pointer(&ev(PointerKind::Down, p.x), v).unwrap();
                s.pointer(&ev(PointerKind::Drag, p.x + 80.0), v).unwrap();
                assert_eq!(s.doc().unwrap().doc.parents[si].pages[pi].width, 480.0);
                assert_eq!(s.doc().unwrap().doc.spreads, before.spreads);
                assert_eq!(s.doc().unwrap().doc.parents[1 - si], before.parents[1 - si]);
                s.pointer(&ev(PointerKind::Up, p.x + 80.0), v).unwrap();
                if alt {
                    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1);
                    assert_eq!(s.doc().unwrap().doc.parents[si].pages[pi].width, 480.0);
                    s.execute("edit.undo", &json!({})).unwrap();
                    assert_eq!(s.doc().unwrap().doc.parents, original.parents);
                    s.execute("edit.redo", &json!({})).unwrap();
                    assert_eq!(s.doc().unwrap().doc.parents[si].pages[pi].width, 480.0);
                    s.execute("edit.undo", &json!({})).unwrap();
                } else {
                    assert!(std::sync::Arc::ptr_eq(&s.doc().unwrap().doc, &original));
                    assert_eq!(s.doc().unwrap().history.undo.len(), undo);
                }
            }
            let c = rect(&s).center();
            s.pointer(&PointerEvent::new(PointerKind::DoubleClick, c.x, c.y), v).unwrap();
            let req = std::mem::take(&mut s.ui_requests);
            assert!(
                matches!(req.last(),Some(crate::UiRequest::Dialog{id,params}) if id=="cmd:layout.parentPageSize" && params["parent"]==before.parents[si].id.0 && params["page"]==pi)
            );
            s.doc().unwrap().doc.check().unwrap();
        }
    }
}

/// Reset To Base with a new Based On: a partial rule edit resolves over the new parent, not the
/// old one.
#[test]
fn reset_to_base_with_a_new_parent_resolves_rule_edits_over_it() {
    let mut s = session();
    let rule = |weight: f64, offset: f64| json!({"on": true, "weight": weight, "color": "[Black]", "offset": offset});
    s.execute("style.paragraph.create", &json!({"name": "Old", "para": {"ruleBelow": rule(3.0, 1.0)}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "New", "para": {"ruleBelow": rule(1.0, 9.0)}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Child", "basedOn": "Old"})).unwrap();
    s.execute("style.paragraph.edit", &json!({"name": "Child", "resetToBase": true, "basedOn": "New", "para": {"ruleBelow": {"weight": 2}}}))
        .unwrap();
    let r = s.doc().unwrap().doc.styles.resolve_para_style("Child").0.rule_below;
    assert_eq!((r.weight, r.offset), (2.0, 9.0), "the offset is the new parent's");
}

/// Paragraph style references are checked: a Based On or Next Style that names no style, or
/// that isn't a name or null, is refused and changes nothing.
#[test]
fn paragraph_style_references_must_name_styles() {
    let mut s = session();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    assert!(s.execute("style.paragraph.create", &json!({"name": "Lost", "nextStyle": "Nowhere"})).is_err());
    assert!(s.doc().unwrap().doc.styles.para("Lost").is_none());
    // On creation too, a reference that isn't a name or null is refused, not dropped.
    for p in [json!({"name": "Lost", "nextStyle": true}), json!({"name": "Lost", "basedOn": 3})] {
        assert!(s.execute("style.paragraph.create", &p).is_err(), "{p}");
        assert!(s.doc().unwrap().doc.styles.para("Lost").is_none(), "{p}");
    }
    assert!(s.execute("style.character.create", &json!({"name": "Lost", "basedOn": ["Body"]})).is_err());
    assert!(s.doc().unwrap().doc.styles.char_style("Lost").is_none());
    s.execute("style.paragraph.create", &json!({"name": "Self", "nextStyle": "Self"})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    for p in [json!({"name": "Body", "basedOn": "Nowhere"}), json!({"name": "Body", "basedOn": 3}), json!({"name": "Body", "nextStyle": true})] {
        assert!(s.execute("style.paragraph.edit", &p).is_err(), "{p}");
    }
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
    s.execute("style.paragraph.edit", &json!({"name": "Body", "basedOn": null, "nextStyle": "Self"})).unwrap();
}

/// The course's chapter 43: with Direct Selection, a circle's selected anchor shows its handles
/// and they drag, reshaping the curve; the handles of the anchors away from it neither show nor
/// catch a press, as in InDesign.
#[test]
fn direct_selection_drags_only_the_handles_around_the_selected_anchor() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let id = s.execute("frame.create", &json!({"rect": [100, 300, 300, 500], "shape": "ellipse"})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [id]})).unwrap();
    s.set_tool("directSelection");
    // Each anchor and its two handles, in the spread.
    let anchors = |s: &Session| {
        let st = s.doc().unwrap();
        let it = st.doc.item(designcraft_doc::ItemId(id)).unwrap();
        it.path.subpaths[0].anchors.iter().map(|a| (it.xf * a.p, it.xf * a.h_in, it.xf * a.h_out)).collect::<Vec<_>>()
    };
    let before = anchors(&s);
    let lowest = |f: &dyn Fn(f64) -> f64| (0..before.len()).min_by(|a, b| f(before[*a].0.y).total_cmp(&f(before[*b].0.y))).unwrap();
    let (bottom, top) = (lowest(&|y| -y), lowest(&|y| y));
    let press = |s: &mut Session, from: designcraft_geom::Point, to: designcraft_geom::Point| {
        s.pointer(&PointerEvent::new(PointerKind::Down, from.x, from.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, (from.x + to.x) / 2.0, (from.y + to.y) / 2.0), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, to.x, to.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, to.x, to.y), v).unwrap();
    };
    // Select the bottom anchor.
    let b = before[bottom].0;
    press(&mut s, b, b);
    assert_eq!(s.doc().unwrap().selection.anchors, [(designcraft_doc::ItemId(id), 0, bottom)]);
    // Its handle drags: the handle moves.
    let h = before[bottom].2;
    press(&mut s, h, h + designcraft_geom::Vec2::new(30.0, 0.0));
    let after = anchors(&s);
    assert!((after[bottom].2 - before[bottom].2).hypot() > 20.0, "the bottom handle moved: {:?} → {:?}", before[bottom], after[bottom]);
    // The top anchor's handle isn't shown, so a press on it doesn't take it.
    let t = before[top].2;
    press(&mut s, t, t + designcraft_geom::Vec2::new(0.0, -30.0));
    let after2 = anchors(&s);
    assert!((after2[top].2 - before[top].2).hypot() < 1e-6, "the top handle stays: {:?} → {:?}", before[top], after2[top]);
}

/// Direct Selection: a marquee over the top edges of two frames selects their top points, and a
/// drag on one of them slants both frames in one undo step (InDesign's way to make a row of
/// parallelograms).
#[test]
fn direct_selection_moves_the_points_of_several_frames_at_once() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};
    let mut s = session();
    let v = ViewInfo::at_zoom(1.0);
    let a = s.execute("frame.create", &json!({"rect": [100, 300, 200, 400]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200, 300, 300, 400]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    s.set_tool("directSelection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 80.0, 280.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 320.0, 320.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 320.0, 320.0), v).unwrap();
    let sel = s.doc().unwrap().selection.clone();
    assert_eq!(sel.anchors.len(), 4, "{:?}", sel.anchors);
    assert!(sel.items.contains(&designcraft_doc::ItemId(a)) && sel.items.contains(&designcraft_doc::ItemId(b)));
    let shift = Mods { shift: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 300.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 136.0, 302.0).with_mods(shift), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 136.0, 302.0).with_mods(shift), v).unwrap();
    let corners = |s: &Session, id: u64| -> Vec<(f64, f64)> {
        let st = s.doc().unwrap();
        let it = st.doc.item(designcraft_doc::ItemId(id)).unwrap();
        it.path.subpaths[0].anchors.iter().map(|an| ((it.xf * an.p).x.round(), (it.xf * an.p).y.round())).collect()
    };
    // Both frames: top points 36 pt to the right, bottom points where they were.
    assert_eq!(corners(&s, a), vec![(136.0, 300.0), (236.0, 300.0), (200.0, 400.0), (100.0, 400.0)]);
    assert_eq!(corners(&s, b), vec![(236.0, 300.0), (336.0, 300.0), (300.0, 400.0), (200.0, 400.0)]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(corners(&s, a), vec![(100.0, 300.0), (200.0, 300.0), (200.0, 400.0), (100.0, 400.0)]);
    assert_eq!(corners(&s, b), vec![(200.0, 300.0), (300.0, 300.0), (300.0, 400.0), (200.0, 400.0)]);
}

#[test]
fn selected_points_follow_their_path() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [100, 300, 200, 400]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200, 300, 300, 400]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"anchors": [[a, 0, 1], [b, 0, 2]]})).unwrap();
    // Shift-clicking a frame off the selection drops its points too.
    s.execute("selection.toggle", &json!({"id": a})).unwrap();
    let id = |n| designcraft_doc::ItemId(n);
    assert_eq!(s.doc().unwrap().selection.anchors, vec![(id(b), 0, 2)]);
    // A point added before the first one: the selected point keeps pointing at the same anchor.
    let l = s.execute("path.create", &json!({"anchors": [{"p": [100, 100]}, {"p": [200, 100]}, {"p": [300, 150]}]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"anchors": [[l, 0, 1]]})).unwrap();
    s.execute("path.appendAnchor", &json!({"id": l, "anchor": {"p": [50, 120]}, "at": "start"})).unwrap();
    let st = s.doc().unwrap();
    let (_, si, ai) = st.selection.anchors[0];
    let it = st.doc.item(id(l)).unwrap();
    assert_eq!((it.xf * it.path.subpaths[si].anchors[ai].p).round(), designcraft_geom::Point::new(200.0, 100.0));
    // `points` that isn't a list is refused, even with an `id` beside it.
    for bad in [json!("x"), json!({"0": 1}), json!(5)] {
        assert!(s.execute("path.moveAnchors", &json!({"points": bad, "id": l, "anchors": [[0, 0]], "dx": 5})).is_err(), "points {bad}");
    }
    for bad in [json!(3), json!(-1), json!("0")] {
        assert!(s.execute("path.appendAnchor", &json!({"id": l, "anchor": {"p": [0, 0]}, "subpath": bad})).is_err(), "subpath {bad}");
    }
    assert_eq!(s.doc().unwrap().doc.item(id(l)).unwrap().path.subpaths[0].anchors.len(), 4, "nothing appended");
}

#[test]
fn direct_selection_pulls_one_corner_of_an_unselected_frame() {
    // Chris Nielsen's "The Adobe InDesign Toolbox" (10:10): with the White Arrow, click outside,
    // then press on a frame's corner and pull it: only that corner moves (a triangle, nearly).
    use designcraft_tools::{PointerEvent, PointerKind, SnapView};
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 612, "height": 792, "facingPages": false})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [156, 219, 455, 569], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let corners = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let it = d.item(designcraft_doc::ItemId(id)).unwrap();
        it.path.subpaths[0].anchors.iter().map(|a| it.xf * a.p).collect::<Vec<_>>()
    };
    let before = corners(&s);
    s.set_tool("directSelection");
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let (a, b) = (at(455.0, 219.0), at(455.0, 150.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, a.x, a.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, a.x, a.y - 30.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, b.x, b.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, b.x, b.y), v).unwrap();
    let after = corners(&s);
    let moved: Vec<_> = before.iter().zip(&after).filter(|(p, q)| (**p - **q).hypot() > 1e-6).collect();
    assert_eq!(moved.len(), 1, "one corner moved: {before:?} → {after:?}");
    assert!((*moved[0].1 - designcraft_geom::Point::new(455.0, 150.0)).hypot() < 1e-6, "{after:?}");
    assert_eq!(s.doc().unwrap().selection.items, [designcraft_doc::ItemId(id)], "the frame is selected");
    // One undo step puts the corner back.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(corners(&s), before);
    // Away from its corners, the White Arrow still drags the whole unselected frame.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let (c, d) = (at(300.0, 219.0), at(300.0, 269.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, c.x, c.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, c.x, c.y + 20.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, d.x, d.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, d.x, d.y), v).unwrap();
    assert!(corners(&s).iter().zip(&before).all(|(p, q)| (p.y - q.y - 50.0).abs() < 1e-6), "{:?}", corners(&s));
}

/// Issue #2564: with Direct Selection, pressing a point of a path that isn't selected selects
/// that point (drawn solid), whether the press is a click or a drag.
#[test]
fn direct_selection_press_on_an_unselected_path_selects_the_point() {
    use designcraft_tools::{PointerEvent, PointerKind, SnapView};
    let mut s = session();
    let id = s.execute("path.create", &json!({"anchors": [{"p": [100, 300]}, {"p": [300, 400]}]})).unwrap()["id"].as_u64().unwrap();
    s.set_tool("directSelection");
    let v = ViewInfo { snap: SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let layout = s.layout();
    let at = |x: f64, y: f64| layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
    let item = designcraft_doc::ItemId(id);
    // A click on the end point.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let p = at(300.0, 400.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, p.x, p.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, p.x, p.y), v).unwrap();
    let sel = s.doc().unwrap().selection.clone();
    assert_eq!(sel.items, [item]);
    assert_eq!(sel.anchors, [(item, 0, 1)], "the clicked point is selected");
    // A drag from the start point: it moves and stays selected.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let (a, b) = (at(100.0, 300.0), at(100.0, 250.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, a.x, a.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, a.x, a.y - 20.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, b.x, b.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, b.x, b.y), v).unwrap();
    let st = s.doc().unwrap();
    let it = st.doc.item(item).unwrap();
    assert!((it.xf * it.path.subpaths[0].anchors[0].p - designcraft_geom::Point::new(100.0, 250.0)).hypot() < 1e-6);
    assert_eq!(st.selection.anchors, [(item, 0, 0)], "the dragged point is selected");
}

#[test]
fn direct_selection_on_a_selected_frame_deletes_only_its_image() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("photo.png");
    std::fs::write(&png, designcraft_render::Rendered { width: 100, height: 100, pixels: vec![40u8; 100 * 100 * 4] }.to_png()).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.place", &json!({"path": png.to_string_lossy(), "frame": frame})).unwrap();
    s.execute("selection.set", &json!({"ids": [frame], "content": false})).unwrap();
    let v = ViewInfo::at_zoom(1.0);
    let click = |s: &mut Session| {
        s.pointer(&PointerEvent::new(PointerKind::Down, 110.0, 150.0), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, 110.0, 150.0), v).unwrap();
    };
    // The frame is selected with the Selection tool, then the image is clicked with Direct Selection.
    s.set_tool("selection");
    click(&mut s);
    assert!(!s.doc().unwrap().selection.content);
    s.set_tool("directSelection");
    click(&mut s);
    assert!(s.doc().unwrap().selection.content, "Direct Selection selects the image inside the selected frame");
    assert!(s.tool_key(ToolKey::Delete, Mods::default(), v).unwrap());
    let st = s.doc().unwrap();
    let it = st.doc.item(designcraft_doc::ItemId(frame)).expect("the frame stays");
    assert!(matches!(it.content, designcraft_doc::Content::Unassigned), "{:?}", it.content);
    assert_eq!(st.selection.items, vec![designcraft_doc::ItemId(frame)]);
    // A frame holding pasted-in items: the click selects them too, so arrow keys move them.
    let inner = s.execute("frame.create", &json!({"rect": [320, 120, 360, 160]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [inner]})).unwrap();
    s.execute("edit.cut", &json!({})).unwrap();
    let holder = s.execute("frame.create", &json!({"rect": [300, 100, 400, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [holder]})).unwrap();
    s.execute("edit.pasteInto", &json!({})).unwrap();
    s.set_tool("selection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 340.0, 140.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 340.0, 140.0), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.items, vec![designcraft_doc::ItemId(holder)]);
    assert!(!s.doc().unwrap().selection.content);
    s.set_tool("directSelection");
    s.pointer(&PointerEvent::new(PointerKind::Down, 340.0, 140.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 340.0, 140.0), v).unwrap();
    let st = s.doc().unwrap();
    assert!(st.selection.content && st.selection.items == [designcraft_doc::ItemId(holder)], "the pasted-in items are selected: {:?}", st.selection);
}

/// Beside an object with text on both sides, every line stays within its segment, however many
/// lines the paragraph needs (the breaker's segment estimate can run out on narrow segments; a
/// line it set for the whole column ran across the object).
#[test]
fn every_line_beside_a_wrap_stays_within_its_segment() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"facingPages": false})).unwrap();
    // Placeholder text: paragraphs of a few sentences, some of them starting beside the object.
    let t = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text", "text": ""})).unwrap();
    s.execute("type.fillWithPlaceholder", &json!({})).unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    s.execute("frame.create", &json!({"rect": [196, 160, 416, 490]})).unwrap();
    s.execute("object.textWrap", &json!({"mode": "boundingBox", "offset": 6})).unwrap();
    let d = &s.doc().unwrap().doc;
    let c = s.cache.get(d, designcraft_doc::StoryId(t["story"].as_u64().unwrap()), None);
    let mut beside = 0;
    for l in c.frames.iter().flat_map(|f| &f.lines) {
        let end = l.glyphs.iter().filter(|g| g.visible).map(|g| g.x + g.adv).fold(l.x0, f64::max);
        assert!(end <= l.x1 + 0.5, "line at {} runs to {end}, past its segment {}..{}", l.baseline, l.x0, l.x1);
        beside += usize::from(l.x1 < 400.0 || l.x0 > 400.0);
    }
    assert!(beside > 20, "lines on both sides of the object: {beside}");
}

fn load_test_images(s: &mut Session, count: usize) {
    let sources: Vec<_> = (0..count)
        .map(|i| {
            let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![(i % 255) as u8; 40 * 20 * 4] }.to_png();
            json!({"base64": cmd::base64_encode(&png), "name": format!("{i}.png")})
        })
        .collect();
    s.execute("place.load", &json!({"files": sources})).unwrap();
}

#[test]
fn image_queue_places_in_order_and_retains_remainder() {
    let mut s = session();
    load_test_images(&mut s, 5);
    let first = s.loaded.unwrap().asset;
    s.execute("place.drop", &json!({"x": 10, "y": 20})).unwrap();
    assert_eq!(s.tool_id(), "placeGun");
    let item = s.doc().unwrap().doc.spreads[0].items.last().unwrap();
    assert!(matches!(&item.content, designcraft_doc::Content::Graphic(g) if g.asset == first));
    let r = s.execute("place.grid", &json!({"rect": [0, 0, 206, 50], "columns": 2, "rows": 1})).unwrap();
    assert_eq!(r["remaining"], 2);
    let id = designcraft_doc::ItemId(r["ids"][1].as_u64().unwrap());
    let item = s.doc().unwrap().doc.item(id).unwrap();
    assert_eq!(item.bounds(), designcraft_geom::Rect::new(106.0, 0.0, 206.0, 50.0));
    if let designcraft_doc::Content::Graphic(g) = &item.content {
        assert_eq!(s.doc().unwrap().doc.assets[&g.asset].name, "2.png");
    } else {
        panic!("expected graphic");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().doc.item(id).is_none(), "the whole grid is one undo step");
    s.execute("place.cancel", &json!({})).unwrap();
    assert!(s.loaded.is_none() && s.loaded_queue.is_empty());
    assert_eq!(s.tool_id(), "selection");
}

#[test]
fn image_grid_and_load_fail_atomically() {
    let mut s = session();
    load_test_images(&mut s, 3);
    let before = s.doc().unwrap().doc.clone();
    let first = s.loaded.unwrap().asset;
    assert!(s.execute("place.load", &json!({"files": [{"base64": "bad"}]})).is_err());
    assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    assert_eq!(s.loaded.unwrap().asset, first);
    for params in [
        json!({"columns": 0}),
        json!({"columns": 101}),
        json!({"rows": 1.5}),
        json!({"gutter": -1}),
        json!({"columnGutter": -1}),
        json!({"rowGutter": "bad"}),
        json!({"columns": 3, "gutter": 1000}),
        json!({"columns": 2, "columnGutter": 100}),
        json!({"rows": 2, "rowGutter": 100}),
    ] {
        let mut p = params;
        p["rect"] = json!([0, 0, 100, 100]);
        assert!(s.execute("place.grid", &p).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
        assert_eq!(s.loaded_queue.len(), 2);
    }
    assert!(s.execute("place.contactSheet", &json!({"margin": 10000})).is_err());
    assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
}

#[test]
fn contact_sheet_adds_pages_and_undoes_as_one_edit() {
    let mut s = session();
    load_test_images(&mut s, 25);
    let pages = s.doc().unwrap().doc.page_count();
    let r = s.execute("place.contactSheet", &json!({"columns": 3, "rows": 4})).unwrap();
    assert_eq!(r["pages"], 3);
    assert_eq!(r["images"], 25);
    let doc = &s.doc().unwrap().doc;
    assert_eq!(doc.page_count(), pages + 3);
    for page_index in pages..pages + 3 {
        let (si, pi) = doc.page_loc(page_index).unwrap();
        let bounds = doc.spreads[si].pages[pi].bounds();
        let items: Vec<_> = doc.spreads[si].items.iter().filter(|i| bounds.contains(i.bounds().center())).collect();
        assert_eq!(items.len(), if page_index == pages + 2 { 1 } else { 12 });
        for item in items {
            assert!(bounds.contains(item.bounds().origin()));
        }
    }
    assert!(s.loaded.is_none() && s.loaded_queue.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_count(), pages);
}

#[test]
fn place_drag_arrows_make_three_by_four_grid_and_escape_cancels() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    load_test_images(&mut s, 13);
    let v = ViewInfo::at_zoom(1.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    for key in [ToolKey::Right, ToolKey::Right, ToolKey::Up, ToolKey::Up, ToolKey::Up] {
        s.tool_key(key, Mods::default(), v).unwrap();
    }
    s.pointer(&PointerEvent::new(PointerKind::Drag, 500.0, 600.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 500.0, 600.0), v).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 12);
    assert!(s.loaded.is_some() && s.loaded_queue.is_empty());
    s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap();
    assert!(s.loaded.is_none());
}

#[test]
fn place_drag_cmd_and_ctrl_arrows_adjust_grid_spacing() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    load_test_images(&mut s, 4);
    let v = ViewInfo::at_zoom(1.0);
    let cmd = Mods { cmd: true, ..Default::default() };
    let ctrl = Mods { ctrl: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 300.0, 300.0), v).unwrap();
    s.tool_key(ToolKey::Right, Mods::default(), v).unwrap();
    s.tool_key(ToolKey::Up, Mods::default(), v).unwrap();
    // Widen horizontal gap with Cmd+Right, narrow vertical gap with Ctrl+Down.
    for _ in 0..4 {
        assert!(s.tool_key(ToolKey::Right, cmd, v).unwrap());
    }
    for _ in 0..2 {
        assert!(s.tool_key(ToolKey::Down, ctrl, v).unwrap());
    }
    s.pointer(&PointerEvent::new(PointerKind::Up, 300.0, 300.0), v).unwrap();
    let items = &s.doc().unwrap().doc.spreads[0].items;
    assert_eq!(items.len(), 4);
    let col_gap = items[1].bounds().x0 - items[0].bounds().x1;
    let row_gap = items[2].bounds().y0 - items[0].bounds().y1;
    assert!(col_gap > 6.0, "expected widened column gap, got {col_gap}");
    assert!((0.0..6.0).contains(&row_gap), "expected narrowed row gap, got {row_gap}");
    assert!(s.loaded.is_none() && s.loaded_queue.is_empty());
    assert_eq!(s.tool_id(), "selection");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().doc.spreads[0].items.is_empty(), "grid placement is one undo step");
}

/// With several images loaded, a release under the drag threshold is still a click: arrows set
/// no grid then, and the next queued image lands at actual size where the press was.
#[test]
fn a_place_click_with_a_queue_places_the_next_image_without_a_grid() {
    use designcraft_tools::{Cursor, Mods, Overlay, PointerEvent, PointerKind, ToolKey};
    let mut s = session();
    load_test_images(&mut s, 3);
    let v = ViewInfo::at_zoom(1.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 500.0), v).unwrap();
    s.tool_key(ToolKey::Right, Mods::default(), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 101.0, 501.0), v).unwrap();
    assert!(s.overlays(v).is_empty(), "no frame or grid under the threshold");
    assert_eq!(s.cursor(designcraft_geom::Point::new(101.0, 501.0), Mods::default(), v), Cursor::LoadedGraphic);
    s.pointer(&PointerEvent::new(PointerKind::Up, 101.0, 501.0), v).unwrap();
    let items = &s.doc().unwrap().doc.spreads[0].items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].bounds(), designcraft_geom::Rect::new(100.0, 500.0, 140.0, 520.0), "actual size at the press");
    assert_eq!(s.loaded_queue.len(), 1, "the next image is loaded");
    // Past the threshold the arrows' grid shows, one cell per column.
    s.pointer(&PointerEvent::new(PointerKind::Down, 100.0, 100.0), v).unwrap();
    s.tool_key(ToolKey::Right, Mods::default(), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 306.0, 150.0), v).unwrap();
    assert_eq!(s.overlays(v).iter().filter(|o| matches!(o, Overlay::Marquee(_))).count(), 2);
    assert_eq!(s.cursor(designcraft_geom::Point::new(306.0, 150.0), Mods::default(), v), Cursor::Crosshair);
}

#[test]
fn undoing_loaded_assets_cancels_every_placement_cursor() {
    for command in ["place.drop", "place.grid", "place.contactSheet"] {
        let mut s = session();
        load_test_images(&mut s, 3);
        s.execute("edit.undo", &json!({})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        let params = if command == "place.contactSheet" { json!({}) } else { json!({"rect": [0, 0, 200, 200]}) };
        assert!(s.execute(command, &params).is_err(), "{command}");
        assert!(s.loaded.is_none(), "{command}");
        assert!(s.loaded_queue.is_empty(), "{command}");
        assert_eq!(s.tool_id(), "selection");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
        load_test_images(&mut s, 2);
        assert!(s.execute("place.drop", &json!({"x": 0, "y": 0})).is_ok());
    }
}

/// Switching, opening or closing a document empties the place cursor and leaves its tool: a click
/// on the canvas then selects, instead of failing with nothing loaded. Another tool stays.
#[test]
fn changing_documents_unloads_the_place_cursor_and_its_tool() {
    let changes: [fn(&mut Session); 3] = [
        |s| s.set_active(0),
        |s| {
            s.execute("file.new", &json!({})).unwrap();
        },
        |s| s.close_document(1),
    ];
    for (n, change) in changes.into_iter().enumerate() {
        let mut s = session();
        s.execute("file.new", &json!({})).unwrap();
        load_test_images(&mut s, 3);
        assert_eq!(s.tool_id(), "placeGun");
        change(&mut s);
        assert!(s.loaded.is_none() && s.loaded_queue.is_empty(), "change {n}");
        assert_eq!(s.tool_id(), "selection", "change {n}");
        // Holding another tool, the change keeps it.
        s.execute("file.new", &json!({})).unwrap();
        s.set_tool("rectangle");
        s.set_active(0);
        assert_eq!(s.tool_id(), "rectangle", "change {n}");
    }
}

/// Closing a background document leaves the active document's place cursor loaded.
#[test]
fn closing_a_background_document_keeps_the_place_cursor() {
    let mut s = session();
    s.execute("file.new", &json!({})).unwrap();
    load_test_images(&mut s, 2);
    s.close_document(0);
    assert!(s.loaded.is_some() && s.loaded_queue.len() == 1);
    assert_eq!(s.tool_id(), "placeGun");
}

/// Issue #1637: with several objects selected, a click on one of them (no drag) makes it the key
/// object, and Align to Key Object leaves it in place. A second click on it drops the key.
#[test]
fn a_click_in_the_selection_makes_the_key_object() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [50.0, 100.0, 100.0, 150.0], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200.0, 120.0, 300.0, 170.0], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    // On the part of the key object that the aligned object never covers, away from the handles.
    let click = |s: &mut Session| {
        s.pointer(&PointerEvent::new(PointerKind::Down, 280.0, 160.0), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, 280.0, 160.0), v).unwrap();
    };
    click(&mut s);
    assert_eq!(s.doc().unwrap().selection.items.len(), 2, "the click keeps both selected");
    // The key is the right-hand object, so aligning left edges to the selection would move it.
    s.execute("object.align", &json!({"edge": "left", "to": "keyObject"})).unwrap();
    let x0 = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds().x0;
    assert!((x0(&s, b) - 200.0).abs() < 1e-6, "the key object moved to {}", x0(&s, b));
    assert!((x0(&s, a) - 200.0).abs() < 1e-6, "the other object is at {}", x0(&s, a));
    // The Align panel and the Control panel send no target: the key object is the default one.
    s.execute("object.align", &json!({"edge": "top"})).unwrap();
    let y0 = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds().y0;
    assert!((y0(&s, b) - 120.0).abs() < 1e-6, "the key object moved to {}", y0(&s, b));
    assert!((y0(&s, a) - 120.0).abs() < 1e-6, "the other object is at {}", y0(&s, a));
    click(&mut s);
    assert_eq!(s.doc().unwrap().selection.key, None, "a click on the key object drops the key");
}

/// Dragging one of several selected objects moves them all and makes no key object.
#[test]
fn dragging_the_selection_makes_no_key_object() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [50.0, 100.0, 100.0, 150.0], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200.0, 100.0, 260.0, 150.0], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    s.set_tool("selection");
    let v = ViewInfo::at_zoom(1.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, 230.0, 125.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 250.0, 135.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 250.0, 135.0), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.key, None);
}

/// Shift-clicking the key object out of the selection drops the key.
#[test]
fn deselecting_the_key_object_drops_the_key() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [50.0, 100.0, 100.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200.0, 100.0, 260.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    s.execute("selection.key", &json!({"id": b})).unwrap();
    assert_eq!(s.doc().unwrap().selection.key, Some(designcraft_doc::ItemId(b)));
    s.execute("selection.toggle", &json!({"id": b})).unwrap();
    assert_eq!(s.doc().unwrap().selection.key, None);
}

/// A key object needs another object to align to: with one object selected there is nothing to key
/// against, and the stored key would turn that object into the target as soon as a second one joins.
#[test]
fn a_single_selected_object_cannot_be_the_key_object() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [50.0, 100.0, 100.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200.0, 120.0, 300.0, 170.0]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    assert!(s.execute("selection.key", &json!({"id": a})).is_err());
    assert_eq!(s.doc().unwrap().selection.key, None);
    s.execute("selection.toggle", &json!({"id": b})).unwrap();
    assert_eq!(s.doc().unwrap().selection.key, None, "the second object joining must not find a key already set");
}

/// With the selection down to the key object alone, Align no longer has a key object: a single
/// object aligns to the page, as before.
#[test]
fn a_lone_key_object_aligns_to_the_page() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [50.0, 100.0, 100.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200.0, 120.0, 300.0, 170.0]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    s.execute("selection.key", &json!({"id": b})).unwrap();
    s.execute("selection.toggle", &json!({"id": a})).unwrap();
    assert_eq!(s.doc().unwrap().selection.key, None);
    s.execute("object.align", &json!({"edge": "left"})).unwrap();
    let x0 = s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().bounds().x0;
    assert!(x0.abs() < 1e-6, "the object is at {x0}, not at the page's left edge");
}

/// Aligning one object alone (`ids`) while it is the key object of a larger selection also takes
/// the page.
#[test]
fn aligning_the_key_object_alone_takes_the_page() {
    let mut s = session();
    let a = s.execute("frame.create", &json!({"rect": [50.0, 100.0, 100.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [200.0, 120.0, 300.0, 170.0]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    s.execute("selection.key", &json!({"id": b})).unwrap();
    s.execute("object.align", &json!({"edge": "left", "ids": [b]})).unwrap();
    let x0 = s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().bounds().x0;
    assert!(x0.abs() < 1e-6, "the object is at {x0}, not at the page's left edge");
}

/// A document whose top layer is hidden and locked (a dieline) opens with new objects going to
/// the topmost layer that is shown and unlocked, not where they couldn't be seen or selected.
#[test]
fn a_document_opens_on_its_topmost_visible_unlocked_layer() {
    let mut s = session();
    s.execute("layer.new", &json!({"name": "Artwork"})).unwrap();
    s.execute("layer.new", &json!({"name": "Dieline"})).unwrap();
    let mut d = (*s.doc().unwrap().doc).clone();
    let top = d.layers.first().unwrap().id;
    d.layers[0].visible = false;
    d.layers[0].locked = true;
    let artwork = d.layers[1].id;
    assert_eq!(d.default_layer(), top);
    let st = DocState::new(d, None);
    assert_eq!(st.active_layer, artwork);
}

/// When every layer is hidden or locked, a document opens on its top layer, as before.
#[test]
fn a_document_with_no_usable_layer_opens_on_its_top_layer() {
    let mut s = session();
    s.execute("layer.new", &json!({"name": "Dieline"})).unwrap();
    let mut d = (*s.doc().unwrap().doc).clone();
    for l in &mut d.layers {
        l.locked = true;
    }
    let top = d.layers[0].id;
    assert_eq!(DocState::new(d, None).active_layer, top);
}

/// Deleting the active layer moves new objects to the topmost layer that is shown and unlocked,
/// not to a hidden, locked top layer.
#[test]
fn deleting_the_active_layer_moves_to_a_usable_layer() {
    let mut s = session();
    s.execute("layer.new", &json!({"name": "Artwork"})).unwrap();
    s.execute("layer.new", &json!({"name": "Dieline"})).unwrap();
    let ids: Vec<_> = s.doc().unwrap().doc.layers.iter().map(|l| l.id).collect();
    let (dieline, artwork, bottom) = (ids[0], ids[1], ids[2]);
    s.execute("layer.set", &json!({"id": dieline.0, "visible": false, "locked": true})).unwrap();
    s.active_mut().unwrap().active_layer = bottom;
    s.execute("layer.delete", &json!({"id": bottom.0})).unwrap();
    assert_eq!(s.doc().unwrap().active_layer, artwork);
}

/// A preview that fails leaves the gesture's starting document with the revision it began at,
/// so a cache keyed by revision does not show the previous preview's contents.
#[test]
fn a_failed_preview_puts_back_the_revision_the_gesture_began_at() {
    let mut s = session();
    let id = s.execute("frame.create", &json!({"rect": [36, 36, 100, 100]})).unwrap()["id"].as_u64().unwrap();
    let (start, before) = (s.doc().unwrap().doc.clone(), s.doc().unwrap().revision);
    s.begin_interaction("Move").unwrap();
    s.preview("transform.move", json!({"ids": [id], "dx": 30, "dy": 0})).unwrap();
    let moved = s.doc().unwrap().revision;
    assert_ne!(moved, before);
    assert!(s.preview("transform.move", json!({"ids": [9999], "dx": 60, "dy": 0})).is_err());
    let st = s.doc().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &start), "the document is the one the gesture began with");
    assert_eq!(st.revision, before, "not {moved}, the revision of the previous preview");
}

#[test]
fn dragging_a_frame_across_its_spread_renumbers_continuing_lists() {
    // Regression: the composition cache keyed list numbering by spread address, and each preview of
    // a drag frees the last preview's spread, so the next copy reused its address and the numbers
    // kept the order from before the drag.
    use designcraft_doc::{ListType, NumberStyle, NumberedList, ParaAttrs, ParaFormat, SpreadRef};
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    let (fa, a, b, dx) = {
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let lid = d.default_layer();
        d.settings.lists.push(NumberedList { name: "Steps".into(), continue_across_stories: true });
        let para = ParaAttrs {
            list_type: Some(ListType::Numbers),
            list_name: Some("Steps".into()),
            number_style: Some(NumberStyle::Arabic),
            number_expression: Some("^#.".into()),
            ..Default::default()
        };
        let fmt = ParaFormat { para, ..Default::default() };
        let (left, right) = (d.spreads[1].pages[0].x, d.spreads[1].pages[1].x);
        let rect = |x: f64| designcraft_geom::Rect::new(x + 36.0, 36.0, x + 200.0, 200.0);
        // `b` (lower id) on the right page, `a` on the left page: `a` numbers first.
        let (_, b) = d.add_text_frame(SpreadRef::Doc(1), rect(right), lid, "b1\nb2", fmt.clone()).unwrap();
        let (fa, a) = d.add_text_frame(SpreadRef::Doc(1), rect(left), lid, "a1\na2", fmt).unwrap();
        (fa, a, b, right - left)
    };
    let cache = designcraft_compose::Cache::new();
    let numbers = |s: &Session, sid| -> String {
        let cs = cache.get(&s.doc().unwrap().doc, sid, None);
        cs.frames
            .iter()
            .flat_map(|f| &f.lines)
            .flat_map(|l| &l.glyphs)
            .filter(|g| g.len == 0 && g.visible)
            .map(|g| g.rendered_char)
            .filter(char::is_ascii_digit)
            .collect()
    };
    assert_eq!((numbers(&s, a), numbers(&s, b)), ("12".into(), "34".into()));
    // Drag `a` onto the right page, where `b` comes first by id; the cache sees every preview.
    s.begin_interaction("Move").unwrap();
    for k in 1..=10 {
        s.preview("transform.move", json!({"dx": dx * f64::from(k) / 10.0, "dy": 0, "ids": [fa.0]})).unwrap();
        numbers(&s, a);
        numbers(&s, b);
    }
    s.commit_interaction().unwrap();
    assert_eq!((numbers(&s, b), numbers(&s, a)), ("12".into(), "34".into()));
}

#[test]
fn selection_tool_drag_and_double_click_at_top_keeps_bottom_aligned_text_in_place() {
    use designcraft_doc::{ItemId, SpreadRef};
    use designcraft_geom::{Point, Rect};
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = session();
    let r = s.execute("frame.create", &json!({"rect": [100, 100, 500, 300], "content": "text", "text": "Line one\nLine two"})).unwrap();
    let id = ItemId(r["id"].as_u64().unwrap());
    let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    s.execute("object.textFrameOptions", &json!({"ids": [id.0], "verticalJustification": "bottom"})).unwrap();
    s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    s.set_tool("selection");

    let baselines = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let cs = s.cache.get(d, sid, None);
        (!cs.is_overset(), cs.frame(id).unwrap().lines.iter().map(|l| l.baseline).collect::<Vec<_>>())
    };
    let (ok0, lines0) = baselines(&s);
    assert!(ok0 && lines0.len() == 2);
    let original = Rect::new(100.0, 100.0, 500.0, 300.0);

    let v = ViewInfo { snap: designcraft_tools::SnapView::OFF, ..ViewInfo::at_zoom(1.0) };
    let canvas_pt = |s: &Session, x: f64, y: f64| s.layout().to_canvas(SpreadRef::Doc(0), Point::new(x, y));

    // Drag the top-center handle down to y = 200: bottom edge and text stay anchored.
    let top = canvas_pt(&s, 300.0, 100.0);
    let mid = canvas_pt(&s, 300.0, 200.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, top.x, top.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, mid.x, mid.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, mid.x, mid.y), v).unwrap();
    let dragged = s.doc().unwrap().doc.item(id).unwrap().bounds();
    let (ok1, lines1) = baselines(&s);
    assert!(ok1 && (dragged.y0 - 200.0).abs() < 1e-6 && (dragged.y1 - 300.0).abs() < 1e-9, "{dragged:?}");
    assert!((lines1[0] - lines0[0]).abs() < 1e-6 && (lines1[1] - lines0[1]).abs() < 1e-6, "{lines0:?} vs {lines1:?}");

    // Undo and drag near the bottom edge (triggering the 1e-3 clamp): y1 still does not drift.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(id).unwrap().bounds(), original);
    let top = canvas_pt(&s, 300.0, 100.0);
    let near_bottom = canvas_pt(&s, 300.0, 299.99);
    s.pointer(&PointerEvent::new(PointerKind::Down, top.x, top.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, near_bottom.x, near_bottom.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, near_bottom.x, near_bottom.y), v).unwrap();
    let clamped = s.doc().unwrap().doc.item(id).unwrap().bounds();
    assert!((clamped.y1 - 300.0).abs() < 1e-9, "bottom edge drifted on clamped drag: {clamped:?}");

    // Undo and double-click the top-center handle: aligns flush with the text while bottom stays pinned.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(id).unwrap().bounds(), original);
    let top = canvas_pt(&s, 300.0, 100.0);
    let undo_before = s.doc().unwrap().history.undo.len();
    s.pointer(&PointerEvent::new(PointerKind::DoubleClick, top.x, top.y), v).unwrap();
    let fitted = s.doc().unwrap().doc.item(id).unwrap().bounds();
    let (ok2, lines2) = baselines(&s);
    assert!(ok2 && (fitted.y1 - 300.0).abs() < 1e-9 && fitted.y0 > 200.0 && fitted.x0 == 100.0 && fitted.x1 == 500.0, "{fitted:?}");
    assert!((lines2[0] - lines0[0]).abs() < 1e-6 && (lines2[1] - lines0[1]).abs() < 1e-6, "{lines0:?} vs {lines2:?}");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(id).unwrap().bounds(), original);
}

/// The Eyedropper clicked on a shape while text is selected gives the text the shape's fill colour
/// (#3497); the text frame keeps its own fill.
#[test]
fn the_eyedropper_on_a_shape_colours_the_selected_text() {
    use designcraft_doc::{ItemId, SpreadRef};
    use designcraft_geom::Point;
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = session();
    s.execute("swatch.create", &json!({"name": "Blue", "color": {"c": 100, "m": 60, "y": 0, "k": 0}})).unwrap();
    let shape = s.execute("frame.create", &json!({"rect": [36, 36, 136, 136]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "Blue", "ids": [shape]})).unwrap();
    let body = s.execute("frame.create", &json!({"rect": [36, 200, 400, 300], "content": "text", "text": "Body copy"})).unwrap();
    let body_id = ItemId(body["id"].as_u64().unwrap());
    s.set_tool("type");
    s.execute("text.select", &json!({"story": body["story"], "anchor": 0, "focus": 4})).unwrap();
    s.execute("tool.select", &json!({"tool": "eyedropper"})).unwrap();

    let pt = s.layout().to_canvas(SpreadRef::Doc(0), Point::new(80.0, 80.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, pt.x, pt.y), ViewInfo::at_zoom(1.0)).unwrap();
    let story = s.doc().unwrap().doc.item(body_id).unwrap().text_frame().unwrap().story;
    let st = s.doc().unwrap().doc.story(story).unwrap().clone();
    assert_eq!(st.format_after(0).over.fill.as_deref(), Some("Blue"));
    assert_ne!(st.format_after(5).over.fill.as_deref(), Some("Blue"), "unselected text keeps its colour");
    assert!(s.doc().unwrap().doc.item(body_id).unwrap().fill.is_none(), "the text frame keeps its fill");
}

/// Choosing the Eyedropper while text is selected keeps the text selection active so clicking
/// another text frame copies its formatting onto the selected text (#3264).
#[test]
fn switching_to_eyedropper_keeps_text_selection_and_copies_formatting() {
    use designcraft_doc::{ItemId, SpreadRef};
    use designcraft_geom::Point;
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = session();
    let head = s.execute("frame.create", &json!({"rect": [36, 36, 400, 100], "content": "text", "text": "Heading"})).unwrap();
    s.execute("text.select", &json!({"story": head["story"], "anchor": 0, "focus": 7})).unwrap();
    s.execute("type.char", &json!({"attrs": {"fontStyle": "Bold", "size": 18}})).unwrap();
    s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();

    let body = s.execute("frame.create", &json!({"rect": [36, 200, 400, 300], "content": "text", "text": "Body copy"})).unwrap();
    let body_id = ItemId(body["id"].as_u64().unwrap());
    s.set_tool("type");
    s.execute("text.select", &json!({"story": body["story"], "anchor": 0, "focus": 4})).unwrap();
    assert!(s.wants_text());

    // Switching to the Eyedropper keeps the text selection active without capturing typing keys.
    s.execute("tool.select", &json!({"tool": "eyedropper"})).unwrap();
    let sel = s.doc().unwrap().selection.text;
    assert_eq!(sel.map(|t| (t.story.0, t.anchor, t.focus)), Some((body["story"].as_u64().unwrap(), 0, 4)));
    assert!(!s.wants_text());

    // Clicking the header frame copies its character and paragraph formatting to the selected text.
    let pt = s.layout().to_canvas(SpreadRef::Doc(0), Point::new(80.0, 50.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, pt.x, pt.y), ViewInfo::at_zoom(1.0)).unwrap();
    let a = s.execute("type.selectionAttrs", &json!({})).unwrap();
    assert_eq!((&a["chars"]["fontStyle"], &a["chars"]["size"], &a["para"]["align"]), (&json!("Bold"), &json!(18.0), &json!("center")), "{a}");
    assert_eq!(s.doc().unwrap().selection.text, sel);

    // Unselected characters in the body frame keep their original size.
    s.execute("text.select", &json!({"story": body["story"], "anchor": 5, "focus": 9})).unwrap();
    assert_eq!(s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["size"], json!(12.0));

    // Switching between Type, Vertical Type and Eyedropper keeps the text selection; leaving for
    // Selection exits text selection and selects the text frame.
    s.set_tool("type");
    assert!(s.doc().unwrap().selection.text.is_some());
    s.set_tool("verticalType");
    assert!(s.doc().unwrap().selection.text.is_some());
    s.set_tool("eyedropper");
    assert!(s.doc().unwrap().selection.text.is_some());
    s.set_tool("selection");
    assert!(s.doc().unwrap().selection.text.is_none());
    assert_eq!(s.doc().unwrap().selection.items, vec![body_id]);
}

/// Post-edit passes pruned by `ItemFlags` (auto-size, live captions, flex layout) still run when
/// enabled on frames sitting in later chunks of a large spread (#3342).
#[test]
fn multi_chunk_spread_runs_autosize_and_live_caption_passes() {
    let mut s = session();
    for i in 0..140u32 {
        let x = 20 + (i % 20) * 12;
        let y = 20 + (i / 20) * 12;
        s.execute("frame.create", &json!({"rect": [x, y, x + 10, y + 10], "shape": "rectangle", "content": "unassigned"})).unwrap();
    }
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 140);

    // Auto-size text frame created past the second 64-item leaf still grows when text is added.
    let tf = s.execute("frame.create", &json!({"rect": [20, 200, 120, 220], "content": "text", "text": "Hi"})).unwrap();
    let tf_id = designcraft_doc::ItemId(tf["id"].as_u64().unwrap());
    s.execute("object.textFrameOptions", &json!({"ids": [tf_id.0], "autoSize": "heightOnly"})).unwrap();
    let h_before = s.doc().unwrap().doc.item(tf_id).unwrap().bounds().height();
    s.execute("text.insert", &json!({"text": "\nLine 2\nLine 3\nLine 4\nLine 5\nLine 6"})).unwrap();
    let h_after = s.doc().unwrap().doc.item(tf_id).unwrap().bounds().height();
    assert!(h_after > h_before, "auto-size frame in a later chunk must grow ({h_before} -> {h_after})");

    // Live caption created on a multi-chunk spread still updates when its source label changes.
    let src = s.execute("frame.create", &json!({"rect": [200, 200, 260, 260], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.label", &json!({"ids": [src], "label": "First"})).unwrap();
    let cap = s.execute("object.caption", &json!({"ids": [src], "text": "{label}", "live": true})).unwrap();
    let cap_id = designcraft_doc::ItemId(cap["ids"][0].as_u64().unwrap());
    let cap_story = s.doc().unwrap().doc.item(cap_id).unwrap().text_frame().unwrap().story;
    assert_eq!(s.doc().unwrap().doc.story(cap_story).unwrap().text, "First");
    s.execute("object.label", &json!({"ids": [src], "label": "Updated"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(cap_story).unwrap().text, "Updated");
}

/// Per-spread pasteboards do not enlarge while moving objects in the margins, enlarge after
/// switching to another view and coming back (for both document and parent spreads), and shrink
/// back to a reasonable size when a far-away object is moved back or deleted (#4071).
#[test]
fn spread_pasteboards_enlarge_on_view_switch_and_shrink_when_distant_items_leave() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    let base = s.layout();
    assert_eq!(base.slots.len(), 3);
    assert_eq!(base.slots[0].pasteboard.y1, base.slots[1].pasteboard.y0);
    assert_eq!(base.slots[1].pasteboard.y1, base.slots[2].pasteboard.y0);

    // Create a large object reaching past spread 1's bottom pasteboard margin.
    let r = s.execute("frame.create", &json!({"spread": 1, "rect": [100, 820, 300, 1250], "content": "unassigned"})).unwrap();
    let id = r["id"].as_u64().unwrap();
    // Moving/creating in the margins does NOT enlarge the pasteboard in the current view.
    let during = s.layout();
    assert_eq!(during.slots[1].pasteboard, base.slots[1].pasteboard);
    assert_eq!(during.slots[2].bounds, base.slots[2].bounds);

    // Switching to another view (parents) and coming back enlarges spread 1's pasteboard.
    s.execute("layout.parents.edit", &json!({"on": true})).unwrap();
    // Parent spreads also have their own pasteboard and enlarge only after switching away and back.
    let parent_base = s.layout();
    assert!(!parent_base.slots.is_empty());
    s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [100, 820, 300, 1200], "content": "unassigned"})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, parent_base.slots[0].pasteboard);
    s.execute("layout.parents.edit", &json!({"on": false})).unwrap();

    let grown = s.layout();
    assert!(grown.slots[1].pasteboard.height() > base.slots[1].pasteboard.height());
    assert!(grown.slots[2].bounds.y0 > base.slots[2].bounds.y0);
    assert_eq!(grown.slots[1].pasteboard.y1, grown.slots[2].pasteboard.y0);

    // Moving the distant object partway back shrinks spread 1's pasteboard smoothly while keeping
    // the object inside it, and moving it back onto the page returns to the base size.
    s.execute("transform.move", &json!({"ids": [id], "dx": 0, "dy": -200})).unwrap();
    let partway = s.layout();
    assert!(partway.slots[1].pasteboard.height() < grown.slots[1].pasteboard.height());
    assert!(partway.slots[1].pasteboard.height() > base.slots[1].pasteboard.height());
    s.execute("transform.move", &json!({"ids": [id], "dx": 0, "dy": -500})).unwrap();
    let moved_back = s.layout();
    assert_eq!(moved_back.slots[1].pasteboard, base.slots[1].pasteboard);
    assert_eq!(moved_back.slots[2].bounds, base.slots[2].bounds);

    // Switching back to parents shows the parent spread's enlarged pasteboard, and deleting its
    // far-away item returns that parent pasteboard to its base size.
    s.execute("layout.parents.edit", &json!({"on": true})).unwrap();
    let parent_grown = s.layout();
    assert!(parent_grown.slots[0].pasteboard.height() > parent_base.slots[0].pasteboard.height());
    let pid = s.doc().unwrap().doc.parents[0].items[0].id.0;
    s.execute("selection.set", &json!({"ids": [pid]})).unwrap();
    s.execute("edit.clear", &json!({})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, parent_base.slots[0].pasteboard);

    // Undo after deleting an expanded distant item restores its enlarged pasteboard; redo shrinks it again.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, parent_grown.slots[0].pasteboard);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, parent_base.slots[0].pasteboard);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, parent_grown.slots[0].pasteboard);

    // Back on document spreads: undo moves the distant item back out and restores the enlarged
    // pasteboard; a bleed-only documentSetup repagination must preserve that expanded pasteboard.
    s.execute("layout.parents.edit", &json!({"on": false})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let restored = s.layout();
    assert_eq!(restored.slots[1].pasteboard, grown.slots[1].pasteboard);
    let old_sp_id = s.doc().unwrap().doc.spreads[1].id;
    s.execute("layout.documentSetup", &json!({"bleed": [9, 9, 9, 9]})).unwrap();
    assert_ne!(s.doc().unwrap().doc.spreads[1].id, old_sp_id, "documentSetup repaginates spreads");
    assert!(s.layout().slots[1].pasteboard.height() > base.slots[1].pasteboard.height(), "expanded pasteboard survives repagination");

    // Activating another document while an interaction preview temporarily moves the distant item
    // onto the page must not shrink the committed pasteboard snapshot when cancelled.
    let expanded_before_preview = s.layout().slots[1].pasteboard;
    s.begin_interaction("Move").unwrap();
    s.preview("transform.move", json!({"ids": [id], "dx": 0, "dy": -700})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.set_active(0);
    s.cancel_interaction();
    assert_eq!(s.layout().slots[1].pasteboard, expanded_before_preview);
}

#[test]
fn closing_document_refreshes_newly_active_pasteboard() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let base_a = s.layout().slots[0].pasteboard;
    s.execute("frame.create", &json!({"rect": [100, 900, 200, 1200], "content": "unassigned"})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, base_a);

    // Open B, create C with a distant item, then close B in background: C stays active and unrefreshed.
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let base_c = s.layout().slots[0].pasteboard;
    s.execute("frame.create", &json!({"rect": [100, 900, 200, 1200], "content": "unassigned"})).unwrap();
    s.close_document(1);
    assert_eq!(s.active_index(), Some(1));
    assert_eq!(s.layout().slots[0].pasteboard, base_c, "background close must not refresh active doc");

    // Closing active C returns to A and refreshes A's pasteboard.
    s.close_document(1);
    assert_eq!(s.active_index(), Some(0));
    assert!(s.layout().slots[0].pasteboard.height() > base_a.height(), "returning to A via close must enlarge pasteboard");

    // Closing index 0 when active switches index 0 to the next doc (same index, different uid) and refreshes it.
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let base_next = s.layout().slots[0].pasteboard;
    s.execute("frame.create", &json!({"rect": [100, 900, 200, 1200], "content": "unassigned"})).unwrap();
    s.set_active(0);
    s.close_document(0);
    assert_eq!(s.active_index(), Some(0));
    assert!(s.layout().slots[0].pasteboard.height() > base_next.height());
}

#[test]
fn autosize_shrink_updates_pasteboard_and_skips_previews() {
    let mut s = session();
    let base_pb = s.layout().slots[0].pasteboard;
    let long_text = "Line\n".repeat(40);
    let tf = s.execute("frame.create", &json!({"rect": [50, 700, 180, 760], "content": "text", "text": long_text})).unwrap();
    let tf_id = designcraft_doc::ItemId(tf["id"].as_u64().unwrap());
    let sid = s.doc().unwrap().doc.item(tf_id).unwrap().text_frame().unwrap().story;
    s.execute("object.textFrameOptions", &json!({"ids": [tf_id.0], "autoSize": "heightOnly"})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, base_pb);

    // Switch view and back to enlarge the pasteboard around the auto-sized tall frame.
    s.execute("layout.parents.edit", &json!({"on": true})).unwrap();
    s.execute("layout.parents.edit", &json!({"on": false})).unwrap();
    let grown_pb = s.layout().slots[0].pasteboard;
    assert!(grown_pb.height() > base_pb.height());

    // A preview interaction that shrinks text must not shrink the pasteboard until committed.
    let len = s.doc().unwrap().doc.story(sid).unwrap().text.len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": len})).unwrap();
    s.begin_interaction("Edit").unwrap();
    s.preview("text.insert", json!({"text": "Hi"})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, grown_pb);
    s.cancel_interaction();
    assert_eq!(s.layout().slots[0].pasteboard, grown_pb);

    // Replacing the story with short text shrinks the heightOnly frame and updates the pasteboard immediately.
    let len = s.doc().unwrap().doc.story(sid).unwrap().text.len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": len})).unwrap();
    s.execute("text.insert", &json!({"text": "Hi"})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, base_pb, "pasteboard must shrink after autosize_changed");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, grown_pb);
}

#[test]
fn transform_resize_on_autosize_frame_defers_pasteboard_shrink() {
    let mut s = session();
    let base_pb = s.layout().slots[0].pasteboard;
    let prose = "Word ".repeat(160);
    let tf = s.execute("frame.create", &json!({"rect": [50, 700, 180, 760], "content": "text", "text": prose})).unwrap();
    let tf_id = designcraft_doc::ItemId(tf["id"].as_u64().unwrap());
    s.execute("object.textFrameOptions", &json!({"ids": [tf_id.0], "autoSize": "heightOnly", "autoSizeReference": "topLeft"})).unwrap();

    // Refresh pasteboards via view switch so the tall auto-sized frame expands the pasteboard.
    s.execute("layout.parents.edit", &json!({"on": true})).unwrap();
    s.execute("layout.parents.edit", &json!({"on": false})).unwrap();
    let grown_pb = s.layout().slots[0].pasteboard;
    assert!(grown_pb.height() > base_pb.height());

    // Temporarily shortening the frame via transform.resize at the same width: autosize restores
    // the text-driven height, so the pasteboard must retain its pre-command expansion.
    let b = s.doc().unwrap().doc.item(tf_id).unwrap().bounds();
    s.execute("transform.resize", &json!({"ids": [tf_id.0], "from": [b.x0, b.y0, b.x1, b.y1], "to": [b.x0, b.y0, b.x1, 760.0]})).unwrap();
    let after_same_w = s.doc().unwrap().doc.item(tf_id).unwrap().bounds();
    assert!((after_same_w.y1 - b.y1).abs() < 1.0, "autosize must restore tall frame height");
    assert_eq!(s.layout().slots[0].pasteboard, grown_pb, "intermediate resize must not discard needed pasteboard expansion");

    // Widening the frame lets the text wrap into fewer lines so the final frame is genuinely
    // shorter, and the pasteboard must shrink to match it.
    s.execute("transform.resize", &json!({"ids": [tf_id.0], "from": [after_same_w.x0, after_same_w.y0, after_same_w.x1, after_same_w.y1], "to": [after_same_w.x0, after_same_w.y0, after_same_w.x0 + 480.0, 760.0]}))
        .unwrap();
    let after_wide = s.doc().unwrap().doc.item(tf_id).unwrap().bounds();
    assert!(after_wide.height() < after_same_w.height(), "widened frame must end up shorter");
    assert!(s.layout().slots[0].pasteboard.height() < grown_pb.height(), "genuinely shorter final frame must shrink pasteboard");

    // Undo restores the pre-command expanded pasteboard.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.layout().slots[0].pasteboard, grown_pb);
}

/// The canvas layout is computed once per document and pasteboard state, and every way the state
/// changes gives the layout a fresh computation would: a command, undo and redo, a document
/// changed in place, new pasteboard extents, hidden spreads, and parent spreads beside document ones.
#[test]
fn canvas_layout_follows_every_change_of_its_inputs() {
    use designcraft_tools::CanvasLayout;
    fn agrees(s: &Session, step: &str) {
        let st = s.doc().unwrap();
        for (parents, hidden) in [(false, true), (false, false), (true, true), (true, false)] {
            let fresh = CanvasLayout::with_extents(&st.doc, parents, Some(&st.pasteboard_bounds), hidden);
            assert_eq!(*st.canvas_layout_with(parents, hidden), fresh, "{step}, parents {parents}, hidden {hidden}");
        }
    }
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    agrees(&s, "new document");
    let first = s.doc().unwrap().canvas_layout();
    assert!(Arc::ptr_eq(&first, &s.doc().unwrap().canvas_layout()), "an unchanged state reuses its layout");

    s.execute("layout.pageSize", &json!({"pages": [1], "width": 900, "height": 300})).unwrap();
    agrees(&s, "page size command");
    assert_ne!(*s.doc().unwrap().canvas_layout(), *first, "the command changed the layout");
    s.execute("edit.undo", &json!({})).unwrap();
    agrees(&s, "undo");
    s.execute("edit.redo", &json!({})).unwrap();
    agrees(&s, "redo");

    // The layouts with and without the hidden spreads are kept apart.
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    agrees(&s, "three spreads");
    let st = s.doc_mut().unwrap();
    Arc::make_mut(&mut Arc::make_mut(&mut st.doc).spreads[1]).hidden = true;
    agrees(&s, "a hidden spread");
    let st = s.doc().unwrap();
    assert_eq!((st.canvas_layout_with(false, true).slots.len(), st.canvas_layout_visible().slots.len()), (3, 2));

    // A document nothing else holds, changed through `Arc::make_mut` after its layout was cached.
    let st = s.doc_mut().unwrap();
    st.doc = Arc::new((*st.doc).clone());
    let before = st.canvas_layout();
    assert_eq!(Arc::strong_count(&st.doc), 1, "the document is changed in place");
    let pb = &mut Arc::make_mut(&mut st.doc).settings.pasteboard;
    pb.1 += 500.0;
    agrees(&s, "document changed in place");
    assert_ne!(*s.doc().unwrap().canvas_layout(), *before);

    let st = s.doc_mut().unwrap();
    let id = st.doc.spreads[0].id;
    let base = st.doc.spreads[0].bounds();
    let before = st.canvas_layout();
    let mut grown = (*st.pasteboard_bounds).clone();
    grown.insert(id, base.union(base + designcraft_geom::Vec2::new(0.0, base.height() * 3.0)));
    st.pasteboard_bounds = Arc::new(grown);
    agrees(&s, "pasteboards grown");
    assert_ne!(*s.doc().unwrap().canvas_layout(), *before);

    let st = s.doc_mut().unwrap();
    st.editing_parents = true;
    assert_eq!(*st.canvas_layout(), *st.canvas_layout_for(true), "editing parents lays out the parents");
}
