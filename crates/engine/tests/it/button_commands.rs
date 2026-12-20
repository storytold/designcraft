//! FND-INTER: button events and action lists, copies that keep their targets, and the actions an
//! export can't carry.

use designcraft_engine::Session;
use serde_json::{Value, json};

fn frame(s: &mut Session, x: f64) -> u64 {
    s.execute("frame.create", &json!({"rect": [x, 72.0, x + 60.0, 120.0]})).unwrap()["id"].as_u64().unwrap()
}

fn button(s: &mut Session, id: u64) -> Value {
    let list = s.execute("button.list", &json!({})).unwrap();
    list.as_array().unwrap().iter().find(|b| b["id"] == id).cloned().unwrap_or(Value::Null)
}

/// The events of button `id` in stored order, each with its actions' kinds and enabled flags.
fn events(s: &mut Session, id: u64) -> Vec<(String, Vec<(String, bool)>)> {
    let b = button(s, id);
    b["events"]
        .as_array()
        .map(|es| {
            es.iter()
                .map(|e| {
                    let actions = e["actions"].as_array().unwrap();
                    let actions = actions.iter().map(|a| (a["action"]["kind"].as_str().unwrap().to_string(), a["enabled"] == true)).collect();
                    (e["event"].as_str().unwrap().to_string(), actions)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The action kinds of `event` in `ev`, in order.
fn kinds(ev: &[(String, Vec<(String, bool)>)], event: &str) -> Vec<String> {
    ev.iter().find(|(e, _)| e == event).map(|(_, a)| a.iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default()
}

fn undo_depth(s: &Session) -> usize {
    s.doc().unwrap().history.undo.len()
}

#[test]
fn action_lists_follow_each_edit_and_undo_restores_the_step_before() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3})).unwrap();
    let b = frame(&mut s, 72.0);
    // Roll Over first: events are stored in event order, not in the order they were added.
    s.execute("button.addAction", &json!({"ids": [b], "event": "rollOver", "action": "nextPage"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "page", "page": 1})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "url", "url": "https://example.com"})).unwrap();
    let added = events(&mut s, b);
    let order: Vec<&str> = added.iter().map(|(e, _)| e.as_str()).collect();
    assert_eq!(order, ["releaseOrTap", "rollOver"], "{added:?}");
    assert_eq!(kinds(&added, "releaseOrTap"), ["goToPage", "goToUrl"], "actions keep the order they were added in");

    let steps = [
        ("button.moveAction", json!({"id": b, "from": 1, "to": 0})),
        ("button.editAction", json!({"id": b, "index": 1, "enabled": false})),
        ("button.removeAction", json!({"id": b, "event": "rollOver", "index": 0})),
    ];
    let mut before = added;
    for (cmd, params) in steps {
        s.execute(cmd, &params).unwrap();
        let after = events(&mut s, b);
        assert_ne!(after, before, "{cmd} changes the list");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(events(&mut s, b), before, "one undo reverses {cmd}");
        s.execute(cmd, &params).unwrap();
        before = after;
    }
    assert_eq!(kinds(&before, "releaseOrTap"), ["goToUrl", "goToPage"], "the move put the second action first");
    assert!(before.iter().all(|(e, _)| e != "rollOver"), "an event whose last action is deleted is gone: {before:?}");
    let page = before.iter().flat_map(|(_, a)| a).find(|(k, _)| k == "goToPage").unwrap();
    assert!(!page.1, "the disabled action stays in the list, switched off");

    // A move past the end puts the action last; an index out of range changes nothing.
    s.execute("button.moveAction", &json!({"id": b, "from": 0, "to": 99})).unwrap();
    assert_eq!(kinds(&events(&mut s, b), "releaseOrTap"), ["goToPage", "goToUrl"]);
    let (list, depth) = (events(&mut s, b), undo_depth(&s));
    assert!(s.execute("button.removeAction", &json!({"id": b, "index": 5})).is_err());
    assert!(s.execute("button.editAction", &json!({"id": b, "index": 5, "enabled": false})).is_err());
    assert_eq!((events(&mut s, b), undo_depth(&s)), (list, depth));
}

#[test]
fn copies_point_at_the_objects_copied_with_them() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let (shower, target) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    let target_of = |s: &mut Session, id: u64| button(s, id)["events"][0]["actions"][0]["action"]["targets"][0]["id"].as_u64();

    // The shower is copied before its target: the copy is completed once the target's copy exists.
    s.execute("selection.set", &json!({"ids": [shower, target]})).unwrap();
    s.execute("edit.duplicate", &json!({})).unwrap();
    let copies: Vec<u64> = s.doc().unwrap().selection.items.iter().map(|i| i.0).collect();
    let shows = |s: &mut Session, id: u64| events(s, id).iter().any(|(_, a)| a.iter().any(|(k, _)| k == "showHide"));
    let shower_copy = copies.iter().copied().find(|c| shows(&mut s, *c)).unwrap();
    let target_copy = copies.iter().copied().find(|c| *c != shower_copy).unwrap();
    assert_eq!(target_of(&mut s, shower_copy), Some(target_copy), "the copy shows the copied target");
    assert_eq!(target_of(&mut s, shower), Some(target), "the original keeps its target");

    // Pasted alone into another document, the action has nothing left to act on.
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert!(r["droppedActions"].as_u64().is_some_and(|n| n > 0), "{r}");
    let pasted = r["ids"][0].as_u64().unwrap();
    assert!(events(&mut s, pasted).iter().all(|(_, a)| a.iter().all(|(k, _)| k != "showHide")), "{:?}", events(&mut s, pasted));
}

#[test]
fn issues_list_what_a_target_cannot_carry_and_what_is_gone() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let parts = [frame(&mut s, 72.0), frame(&mut s, 144.0)];
    let m = s.execute("states.create", &json!({"ids": parts})).unwrap()["id"].as_u64().unwrap();
    let b = frame(&mut s, 300.0);
    let warnings = |s: &mut Session| -> Vec<String> {
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(str::to_string)).collect()
    };
    let without = warnings(&mut s);
    s.execute("button.addAction", &json!({"ids": [b], "event": "rollOver", "action": "state", "object": m, "state": 1})).unwrap();
    let name = button(&mut s, b)["name"].as_str().unwrap().to_string();
    assert!(!name.is_empty(), "adding an action names the button");
    let names_it = |ws: &[String]| ws.iter().any(|w| w.contains(&format!("\"{name}\"")));
    let issues = |s: &mut Session, target: &str| -> Vec<String> {
        let r = s.execute("button.issues", &json!({"target": target})).unwrap();
        r.as_array().unwrap().iter().filter(|i| i["id"] == b).map(|i| i["reason"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(issues(&mut s, "pdf"), ["unsupported"], "PDF carries no state actions yet");
    assert!(issues(&mut s, "preview").is_empty(), "the preview runs them");
    assert!(!names_it(&without) && names_it(&warnings(&mut s)), "the PDF export reports the action it leaves out, by its button");

    s.execute("edit.clear", &json!({"ids": [m]})).unwrap();
    assert_eq!(issues(&mut s, "preview"), ["broken"], "with its object deleted the action is broken");
}

/// A destination in another file that a document holds (read from a file, not made by a command) is checked as a
/// command checks it: a network share is a missing target the export leaves out, and its anchors are never read.
#[test]
fn a_stored_destination_on_a_network_share_is_broken_and_never_read() {
    use designcraft_doc::{ActionEntry, ButtonAction, ButtonEvent, Zoom};
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let b = frame(&mut s, 72.0);
    s.execute("button.addAction", &json!({"ids": [b], "action": "destination", "document": "other.designcraft", "anchorName": "Intro"})).unwrap();
    let issues = |s: &mut Session| -> Vec<String> {
        let r = s.execute("button.issues", &json!({})).unwrap();
        r.as_array().unwrap().iter().filter(|i| i["id"] == b).map(|i| i["reason"].as_str().unwrap().to_string()).collect()
    };
    assert!(issues(&mut s).is_empty(), "a relative path is a destination the PDF carries");
    let share = "//attacker/share/a.designcraft";
    let doc = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    doc.update_placed_items(
        |it| it.id.0 == b,
        |it| {
            let action = ButtonAction::GoToDestination { anchor: 0, document: share.into(), anchor_name: "Intro".into(), zoom: Zoom::Inherit };
            if let Some(button) = it.button.as_mut() {
                button.set_actions(ButtonEvent::ReleaseOrTap, vec![ActionEntry::new(action)]);
            }
        },
    );
    assert_eq!(issues(&mut s), ["broken"], "the export leaves the share out and says so");
    assert!(s.execute("anchor.list", &json!({"path": share})).is_err(), "the share's anchors are not read");
}

#[test]
fn hostile_action_params_are_errors_that_leave_the_document_alone() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let parts = [frame(&mut s, 72.0), frame(&mut s, 144.0)];
    let m = s.execute("states.create", &json!({"ids": parts})).unwrap()["id"].as_u64().unwrap();
    let (b, plain) = (frame(&mut s, 300.0), frame(&mut s, 400.0));
    let depth = undo_depth(&s);
    let refused = [
        json!({"action": "openFile", "path": r"\\host\share\x"}),
        json!({"action": "openFile", "path": "//host/x"}),
        json!({"action": "openFile", "path": "file:///etc/passwd"}),
        json!({"action": "openFile", "path": "javascript:x"}),
        json!({"action": "openFile", "path": " javascript:x"}),
        json!({"action": "openFile", "path": "docs/a\u{0}.pdf"}),
        json!({"action": "showHide", "targets": [{"id": plain, "show": true}]}),
        json!({"action": "state", "object": m, "state": 9}),
        json!({"action": 5}),
    ];
    for params in refused {
        let mut p = params.clone();
        p["ids"] = json!([b]);
        assert!(s.execute("button.addAction", &p).is_err(), "{params} is refused");
    }
    assert_eq!(undo_depth(&s), depth, "no refused call made an undo step");
    assert!(button(&mut s, b).is_null(), "no refused call made a button");
    for path in ["docs/a.pdf", r"C:\a.pdf"] {
        s.execute("button.addAction", &json!({"ids": [b], "action": "openFile", "path": path})).unwrap();
    }
    assert_eq!(events(&mut s, b)[0].1.len(), 2, "a relative path and a local absolute path are accepted");
}
