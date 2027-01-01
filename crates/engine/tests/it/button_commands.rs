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

/// An address a file holds, in the event lists or in the single-action field older files have, is opened and
/// exported only when a command would take it; the rest are named as actions the output leaves out, and saving keeps
/// them as they were.
#[test]
fn a_stored_unsafe_address_is_never_opened_and_is_reported() {
    let stored: [(&str, Option<&str>); 9] = [
        ("https://example.com/a", None),
        ("MAILTO:a@example.com", None),
        ("javascript:alert(1)", Some("unsupported")),
        ("JavaScript:alert(1)", Some("unsupported")),
        ("file:///etc/passwd", Some("unsupported")),
        ("//host/share", Some("unsupported")),
        (" https://example.com/b", Some("unsupported")),
        ("https:", Some("unsupported")),
        ("", Some("broken")),
    ];
    for legacy in [false, true] {
        for (url, reason) in stored {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            let b = frame(&mut s, 72.0);
            s.execute("button.set", &json!({"ids": [b], "action": "url", "url": "https://placeholder.example/"})).unwrap();
            // The document as a file that holds `url` gives it, read back through the format.
            let mut file = serde_json::to_value(&*s.doc().unwrap().doc).unwrap();
            let item = file.pointer_mut("/spreads/0/items/0").unwrap().as_object_mut().unwrap();
            assert_eq!(item["id"], b);
            if legacy {
                item.remove("buttonEvents").unwrap();
                item.insert("button".into(), json!({"kind": "goToUrl", "url": url}));
            } else {
                *item["buttonEvents"].pointer_mut("/events/0/actions/0/action/url").unwrap() = json!(url);
            }
            let mut read: designcraft_doc::Document = serde_json::from_value(file).unwrap();
            read.migrate_legacy_buttons();
            s.doc_mut().unwrap().doc = std::sync::Arc::new(read);

            let press = s.execute("button.press", &json!({"id": b})).unwrap();
            let effect = &press["effects"][0];
            let context = format!("{url:?}, legacy {legacy}: {press}");
            for target in ["pdf", "preview"] {
                let issues = s.execute("button.issues", &json!({"target": target})).unwrap();
                let reasons: Vec<&str> = issues.as_array().unwrap().iter().map(|i| i["reason"].as_str().unwrap()).collect();
                assert_eq!(reasons, reason.into_iter().collect::<Vec<_>>(), "{target}, {context}");
            }
            for standard in ["none", "x4"] {
                let export = s.execute("file.exportPdf", &json!({"standard": standard})).unwrap();
                let named = export["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("\"Button 1\"")));
                assert_eq!(named, reason.is_some(), "{standard}, {context}, {}", export["warnings"]);
            }
            match reason {
                None => assert_eq!(effect["openUrl"]["url"], url, "{context}"),
                Some(reason) => {
                    assert_eq!(effect["skipped"]["reason"], reason, "{context}");
                    assert!(!press.to_string().contains("openUrl"), "{context}");
                }
            }
            assert_eq!(button(&mut s, b)["action"]["url"], url, "the stored value stays: {context}");
        }
    }
}

/// A deleted anchor's id can go to the next anchor made in its story; the destination named the
/// deleted one, so it stays broken instead of jumping to the newcomer.
#[test]
fn a_destination_stays_broken_after_a_new_anchor_takes_the_deleted_ones_place() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let tf = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Intro and more"})).unwrap();
    let select = |s: &mut Session, from: usize, to: usize| {
        s.execute("text.select", &json!({"story": tf["story"].clone(), "anchor": from, "focus": to})).unwrap();
    };
    select(&mut s, 0, 0);
    let intro = s.execute("anchor.create", &json!({"name": "Intro"})).unwrap()["id"].clone();
    let b = frame(&mut s, 450.0);
    s.execute("button.addAction", &json!({"ids": [b], "action": "destination", "anchor": intro})).unwrap();
    let broken = |s: &mut Session| -> bool {
        let r = s.execute("button.issues", &json!({})).unwrap();
        r.as_array().unwrap().iter().any(|i| i["id"] == b && i["reason"] == "broken" && i["action"] == "goToDestination")
    };
    assert!(!broken(&mut s), "the anchor is there");

    // Delete the anchor's mark, then make another anchor in the same story.
    select(&mut s, 0, designcraft_doc::ANCHOR_MARK.len_utf8());
    s.execute("text.delete", &json!({})).unwrap();
    assert!(broken(&mut s), "the anchor is gone");
    select(&mut s, 5, 5);
    let unrelated = s.execute("anchor.create", &json!({"name": "Unrelated"})).unwrap()["id"].clone();
    assert_eq!(unrelated, intro, "the new anchor takes the deleted one's id (what this test is about)");

    assert!(broken(&mut s), "the action named Intro, so it stays broken");
    let press = s.execute("button.press", &json!({"id": b})).unwrap().to_string();
    assert!(press.contains("skipped") && !press.contains("goToPage"), "the preview doesn't jump to the new anchor: {press}");
}

#[test]
fn a_zoom_edit_that_resends_a_broken_destination_keeps_it_broken() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let tf = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Intro and more"})).unwrap();
    let select = |s: &mut Session, from: usize, to: usize| {
        s.execute("text.select", &json!({"story": tf["story"].clone(), "anchor": from, "focus": to})).unwrap();
    };
    select(&mut s, 0, 0);
    let intro = s.execute("anchor.create", &json!({"name": "Intro"})).unwrap()["id"].clone();
    let b = frame(&mut s, 450.0);
    s.execute("button.addAction", &json!({"ids": [b], "action": "destination", "anchor": intro})).unwrap();
    select(&mut s, 0, designcraft_doc::ANCHOR_MARK.len_utf8());
    s.execute("text.delete", &json!({})).unwrap();
    select(&mut s, 5, 5);
    let unrelated = s.execute("anchor.create", &json!({"name": "Unrelated"})).unwrap()["id"].clone();
    assert_eq!(unrelated, intro, "the new anchor takes the deleted one's id (what this test is about)");

    // The panel's zoom row sends the whole stored action with the new zoom.
    let resend = json!({"ids": [b], "index": 0, "action": "destination", "anchor": intro, "document": "", "anchorName": "Intro", "zoom": "fitPage"});
    s.execute("button.editAction", &resend).unwrap();
    let issues = s.execute("button.issues", &json!({})).unwrap();
    let broken = issues.as_array().unwrap().iter().any(|i| i["id"] == b && i["reason"] == "broken" && i["action"] == "goToDestination");
    assert!(broken, "resending the stored anchor doesn't point the action at the new anchor: {issues}");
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

#[test]
fn issues_report_a_missing_page_and_a_show_target_that_is_no_longer_a_button() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let (b, target) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.set", &json!({"ids": [b], "action": "page", "page": 0})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "showHide", "targets": [{"id": target, "show": false}]})).unwrap();
    let broken = |s: &mut Session| -> Vec<String> {
        let r = s.execute("button.issues", &json!({"target": "preview"})).unwrap();
        r.as_array().unwrap().iter().filter(|i| i["id"] == b && i["reason"] == "broken").map(|i| i["action"].as_str().unwrap().to_string()).collect()
    };
    assert!(broken(&mut s).is_empty(), "{:?}", broken(&mut s));

    s.execute("button.editAction", &json!({"ids": [b], "index": 0, "action": "page", "page": 1})).unwrap();
    s.execute("button.set", &json!({"ids": [target], "action": "none"})).unwrap();
    assert_eq!(broken(&mut s), ["goToPage", "showHide"], "a page past the last and a plain object are gone targets");
    s.execute("button.press", &json!({"id": b})).unwrap();
    let shown = s.execute("button.previewState", &json!({})).unwrap()["shown"].clone();
    assert!(shown.get(target.to_string()).is_none(), "the preview leaves the plain object alone: {shown}");
}

#[test]
fn named_ids_reach_a_button_anchored_in_text_with_nothing_selected() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let host = s.execute("frame.create", &json!({"rect": [10, 100, 200, 220], "content": "text", "text": "Host"})).unwrap();
    let b = frame(&mut s, 300.0);
    s.execute("anchored.insert", &json!({"ids": [b], "story": host["story"], "pos": 0})).unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "firstPage"})).unwrap();
    s.execute("button.hiddenUntilTriggered", &json!({"ids": [b], "hidden": true})).unwrap();
    assert_eq!(kinds(&events(&mut s, b), "releaseOrTap"), ["goToFirstPage"]);
}

#[test]
fn pasting_into_a_document_in_another_folder_keeps_relative_paths_naming_the_same_files() {
    let root = std::env::temp_dir().join("fnd-inter-paths");
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.doc_mut().unwrap().path = Some(root.join("a").join("a.designcraft").to_string_lossy().into_owned());
    let b = frame(&mut s, 72.0);
    s.execute("button.set", &json!({"ids": [b], "action": "destination", "document": "target.designcraft", "anchorName": "Intro"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "openFile", "path": "docs/x.pdf"})).unwrap();
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();

    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.doc_mut().unwrap().path = Some(root.join("b").join("b.designcraft").to_string_lossy().into_owned());
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let pasted = r["ids"][0].as_u64().unwrap();
    let actions = button(&mut s, pasted)["events"][0]["actions"].clone();
    assert_eq!(actions[0]["action"]["document"], "../a/target.designcraft", "{actions}");
    assert_eq!(actions[1]["action"]["path"], "../a/docs/x.pdf", "{actions}");
}

/// `path` with its `.` and `..` parts worked out, without reading the file system.
fn lexical(path: &std::path::Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// A file closed after a copy and opened again is another document: its ids may have gone to other objects, so a
/// paste into it keeps no action on an object left behind.
#[test]
fn a_paste_into_its_source_file_opened_again_drops_actions_on_objects_left_behind() {
    let dir = std::env::temp_dir().join(format!("fnd-inter-reopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.designcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let (shower, target) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.set", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.close", &json!({})).unwrap();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["droppedActions"].as_u64(), Some(1), "{r}");
}

/// One file open twice: each copy gives the ids after the file's to objects of its own, and either may save over
/// the file, so a paste from one into the other keeps no action on an object left behind.
#[test]
fn a_paste_into_the_same_file_open_twice_drops_actions_on_objects_left_behind() {
    let dir = std::env::temp_dir().join(format!("fnd-inter-open-twice-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.designcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let shower = frame(&mut s, 72.0);
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    s.execute("file.open", &json!({"path": path})).unwrap();

    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let target = frame(&mut s, 200.0);
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.set", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.save", &json!({})).unwrap();

    s.execute("file.activate", &json!({"index": 1})).unwrap();
    let own = frame(&mut s, 200.0);
    // The file changed on disk, so it saves under another name first, then over the file.
    s.execute("file.saveAs", &json!({"path": dir.join("g.designcraft").to_string_lossy()})).unwrap();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["droppedActions"].as_u64(), Some(1), "{r} (own object {own}, the other copy's target {target})");
}

/// File › Revert replaces the document with its file, which may give the ids after the file's to other objects, so
/// a paste after it keeps no action on an object left behind.
#[test]
fn a_paste_after_a_revert_drops_actions_on_objects_left_behind() {
    let dir = std::env::temp_dir().join(format!("fnd-inter-revert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.designcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let (shower, target) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.set", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    frame(&mut s, 300.0);
    s.execute("file.revert", &json!({})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["droppedActions"].as_u64(), Some(1), "{r}");
}

/// Undo takes objects away but not their ids: an object made after the undo never gets the id of one a copy still
/// names, so the pasted action can't act on it.
#[test]
fn a_paste_after_undo_gave_a_target_id_to_a_new_object_does_not_target_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let target = frame(&mut s, 72.0);
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    let shower = frame(&mut s, 200.0);
    s.execute("button.addAction", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": false}]})).unwrap();
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    while undo_depth(&s) > 0 {
        s.execute("edit.undo", &json!({})).unwrap();
    }

    let new = frame(&mut s, 300.0);
    s.execute("button.set", &json!({"ids": [new], "action": "nextPage"})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let pasted = r["ids"][0].as_u64().unwrap();
    let actions = button(&mut s, pasted)["events"][0]["actions"].clone();
    let targets: Vec<u64> = actions
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|a| a["action"]["targets"].as_array().cloned().unwrap_or_default())
        .filter_map(|t| t["id"].as_u64())
        .collect();
    assert!(!targets.contains(&new), "the paste acts on {new}, made after the undo: {actions}");
}

/// The same for a cross-reference: a text anchor made after an undo never takes the id of one a copied
/// cross-reference names.
#[test]
fn a_cross_reference_pasted_after_undo_does_not_find_an_anchor_made_after_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let text_frame = |s: &mut Session, y: f64, text: &str| {
        let r = s.execute("frame.create", &json!({"rect": [36.0, y, 300.0, y + 60.0], "content": "text", "text": text})).unwrap();
        (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap())
    };
    let anchor_at_start = |s: &mut Session, story: u64, name: &str| {
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        s.execute("anchor.create", &json!({"name": name})).unwrap();
        let anchors = s.execute("anchor.list", &json!({})).unwrap();
        anchors.as_array().unwrap().iter().find(|a| a["name"] == name).unwrap()["id"].as_u64().unwrap()
    };
    let (_, destination) = text_frame(&mut s, 36.0, "Destination paragraph");
    let first = anchor_at_start(&mut s, destination, "first");
    let (referrer, story) = text_frame(&mut s, 120.0, "See ");
    s.execute("text.select", &json!({"story": story, "anchor": 4, "focus": 4})).unwrap();
    s.execute("xref.insert", &json!({"anchor": first})).unwrap();
    s.execute("selection.set", &json!({"ids": [referrer]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    while undo_depth(&s) > 0 {
        s.execute("edit.undo", &json!({})).unwrap();
    }

    let (_, unrelated) = text_frame(&mut s, 36.0, "Unrelated paragraph");
    let later = anchor_at_start(&mut s, unrelated, "later");
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let pasted = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap())).and_then(|i| i.text_frame()).unwrap().story.0;
    let xrefs = s.execute("xref.list", &json!({})).unwrap();
    let pasted_xref = xrefs.as_array().unwrap().iter().find(|x| x["story"] == pasted).cloned().unwrap();
    assert_ne!(pasted_xref["target"].as_u64(), Some(later), "the pasted cross-reference finds the anchor made after the undo: {pasted_xref}");
}

/// A file saved after an undo keeps the ids the undo put aside taken, so the file opened again doesn't give them
/// to new objects either.
#[test]
fn a_file_saved_after_undo_does_not_reuse_the_ids_undo_put_aside() {
    let dir = std::env::temp_dir().join(format!("fnd-inter-undo-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("u.designcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let undone = frame(&mut s, 72.0);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let new = frame(&mut s, 200.0);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(new > undone, "the reopened file gives {new} to a new object; undo put aside {undone}");
}

/// Keeping undone ids taken is not an edit: after an undo, a command that changes nothing (a selection, a refused
/// edit) leaves the very document undo put back, and the next new object still gets an id the undo didn't put aside.
#[test]
fn commands_that_change_nothing_after_undo_keep_the_document_undo_put_back() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let kept = frame(&mut s, 72.0);
    let undone = frame(&mut s, 200.0);
    s.execute("edit.undo", &json!({})).unwrap();
    let doc = std::sync::Arc::clone(&s.doc().unwrap().doc);
    s.execute("selection.set", &json!({"ids": [kept]})).unwrap();
    assert!(s.execute("frame.create", &json!({"rect": "nowhere"})).is_err());
    assert!(std::sync::Arc::ptr_eq(&s.doc().unwrap().doc, &doc), "a command that changed nothing replaced the document");
    let new = frame(&mut s, 300.0);
    assert!(new > undone, "the new object gets {new}; undo put aside {undone}");
}

/// A clipboard manager may take the clipboard over, so a copy comes back as the private flavour: pasted into the
/// document it came from, it keeps its actions on objects left behind.
#[test]
fn a_paste_of_its_own_copy_back_from_the_system_clipboard_keeps_actions_on_objects_left_behind() {
    use designcraft_engine::clipboard::{decode_private, encode_private};
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let (shower, target) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.set", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let bytes = encode_private(s.clipboard.as_ref().unwrap()).expect("the flavour");
    s.clipboard = Some(decode_private(&bytes).expect("it decodes"));
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert!(r.get("droppedActions").is_none(), "{r}");
    let pasted = r["ids"][0].as_u64().unwrap();
    assert_eq!(kinds(&events(&mut s, pasted), "releaseOrTap"), ["showHide"]);
}

/// Another process with the same file open gives the ids after the file's to objects of its own, so a clipping
/// from it can't keep an action on an object that wasn't copied.
#[test]
fn a_paste_from_another_process_drops_actions_on_objects_left_behind() {
    use designcraft_engine::clipboard::{decode_private, encode_private};
    let dir = std::env::temp_dir().join(format!("fnd-inter-other-process-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.designcraft").to_string_lossy().into_owned();
    let mut a = Session::new();
    a.execute("file.new", &json!({"pages": 1})).unwrap();
    let shower = frame(&mut a, 72.0);
    a.execute("file.saveAs", &json!({"path": path})).unwrap();
    let mut b = Session::new();
    b.execute("file.open", &json!({"path": path})).unwrap();

    let target = frame(&mut a, 200.0);
    a.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    a.execute("button.set", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    a.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    a.execute("edit.copy", &json!({})).unwrap();
    let bytes = encode_private(a.clipboard.as_ref().unwrap()).expect("the flavour");

    let own = frame(&mut b, 300.0);
    b.execute("file.save", &json!({})).unwrap();
    b.clipboard = Some(decode_private(&bytes).expect("it decodes"));
    let r = b.execute("edit.paste", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["droppedActions"].as_u64(), Some(1), "{r} (own object {own}, other process's target {target})");
}

/// Two documents made in the same second (always, on the web) with different titles: a copy from one that is
/// closed before the paste is still another document's copy in the other.
#[test]
fn a_paste_after_its_source_closed_drops_actions_on_objects_left_behind() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "title": "A"})).unwrap();
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).created = 0;
    let (shower, target) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": target, "show": true}]})).unwrap();
    s.execute("selection.set", &json!({"ids": [shower]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();

    s.execute("file.new", &json!({"pages": 1, "title": "B"})).unwrap();
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).created = 0;
    s.execute("file.close", &json!({"index": 0})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert_eq!(r["droppedActions"].as_u64(), Some(1), "{r}");
    let pasted = r["ids"][0].as_u64().unwrap();
    assert!(kinds(&events(&mut s, pasted), "releaseOrTap").is_empty(), "{:?}", events(&mut s, pasted));
}

#[test]
fn a_paste_after_its_source_closed_keeps_relative_paths_naming_the_same_files() {
    let root = std::env::temp_dir().join("fnd-inter-paths-closed");
    let (from, to) = (root.join("a"), root.join("b"));
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.doc_mut().unwrap().path = Some(from.join("a.designcraft").to_string_lossy().into_owned());
    let b = frame(&mut s, 72.0);
    s.execute("button.set", &json!({"ids": [b], "action": "destination", "document": "target.designcraft", "anchorName": "Intro"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "openFile", "path": "docs/x.pdf"})).unwrap();
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();

    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.doc_mut().unwrap().path = Some(to.join("b.designcraft").to_string_lossy().into_owned());
    s.execute("file.close", &json!({"index": 0})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let pasted = r["ids"][0].as_u64().unwrap();
    let actions = button(&mut s, pasted)["events"][0]["actions"].clone();
    let named = |key: &str, i: usize| lexical(&to.join(actions[i]["action"][key].as_str().unwrap()));
    assert_eq!(named("document", 0), lexical(&from.join("target.designcraft")), "{actions}");
    assert_eq!(named("path", 1), lexical(&from.join("docs/x.pdf")), "{actions}");
}

/// A button press runs on the preview beside the document, so it leaves the IME's marked text to the IME.
#[test]
fn button_preview_commands_leave_an_ime_composition_open() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let b = frame(&mut s, 72.0);
    s.execute("button.set", &json!({"ids": [b], "action": "lastPage"})).unwrap();
    let story = s.execute("frame.create", &json!({"rect": [36, 200, 300, 400], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    s.set_tool("type");
    s.tool_preedit("Marked", Some(0..6), designcraft_engine::ViewInfo::default()).unwrap();
    let (revision, steps) = (s.doc().unwrap().revision, undo_depth(&s));
    for (id, params) in [("button.press", json!({"id": b})), ("button.resetPreview", json!({}))] {
        s.execute(id, &params).unwrap();
        assert!(s.tool_composing(), "{id} ended the composition");
        assert_eq!(s.doc().unwrap().revision, revision, "{id} changed the document");
    }
    assert_eq!(undo_depth(&s), steps);
    s.tool_ime_commit("Committed", designcraft_engine::ViewInfo::default()).unwrap();
    assert!(!s.tool_composing());
    let text = s.execute("story.get", &json!({"story": story})).unwrap()["text"].clone();
    assert_eq!(text, "Committed");
    assert_eq!(undo_depth(&s), steps + 1, "the commit is one undo step");
}

/// What the actions of `it`'s button name, in order: Show/Hide targets, state objects and destination anchors.
fn named_by(it: &designcraft_doc::Item) -> Vec<u64> {
    use designcraft_doc::ButtonAction;
    let actions = it.button.iter().flat_map(|b| &b.events).flat_map(|e| &e.actions);
    actions
        .flat_map(|a| match &a.action {
            ButtonAction::ShowHide { targets } => targets.iter().map(|t| t.id.0).collect(),
            ButtonAction::GoToState { object, .. } => vec![object.0],
            ButtonAction::GoToDestination { anchor, .. } => vec![*anchor],
            _ => Vec::new(),
        })
        .collect()
}

/// Duplicate Layer gives every copy ids of its own, so a copied button acts on the copies of the objects and text
/// anchor it names (anchored ones included), and the original keeps its own.
#[test]
fn duplicate_layer_points_copied_actions_at_the_copied_targets() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let layer = s.doc().unwrap().active_layer;
    let parts = [frame(&mut s, 72.0), frame(&mut s, 144.0)];
    let m = s.execute("states.create", &json!({"ids": parts})).unwrap()["id"].as_u64().unwrap();
    let b = frame(&mut s, 300.0);
    s.execute("button.set", &json!({"ids": [b], "action": "firstPage"})).unwrap();
    let host = s.execute("frame.create", &json!({"rect": [72, 200, 300, 300], "content": "text", "text": "Host"})).unwrap();
    s.execute("text.select", &json!({"story": host["story"], "anchor": 4, "focus": 4})).unwrap();
    let anchor = s.execute("anchor.create", &json!({"name": "Top"})).unwrap()["id"].as_u64().unwrap();
    let c = frame(&mut s, 400.0);
    s.execute("anchored.insert", &json!({"ids": [c], "story": host["story"], "pos": 0})).unwrap();
    s.execute("button.addAction", &json!({"ids": [c], "action": "showHide", "targets": [{"id": b, "show": true}]})).unwrap();
    let a = frame(&mut s, 500.0);
    let targets = json!([{"id": b, "show": false}, {"id": c, "show": true}]);
    s.execute("button.addAction", &json!({"ids": [a], "action": "showHide", "targets": targets})).unwrap();
    s.execute("button.addAction", &json!({"ids": [a], "action": "state", "object": m, "state": 1})).unwrap();
    s.execute("button.addAction", &json!({"ids": [a], "action": "destination", "anchor": anchor})).unwrap();

    let copy_layer = s.execute("layer.duplicate", &json!({"id": layer.0})).unwrap()["id"].as_u64().unwrap();
    let d = &s.doc().unwrap().doc;
    let item = |id: u64| d.placed_items().into_iter().find(|i| i.id.0 == id).unwrap();
    let copies: Vec<&designcraft_doc::Item> = d.placed_items().into_iter().filter(|i| i.layer.0 == copy_layer).collect();
    let only = |pick: &dyn Fn(&designcraft_doc::Item) -> bool| -> &designcraft_doc::Item {
        let found: Vec<_> = copies.iter().copied().filter(|i| pick(i)).collect();
        assert_eq!(found.len(), 1, "one copy matches");
        found[0]
    };
    let m_copy = only(&|i| !i.states.is_empty()).id.0;
    let b_copy = only(&|i| i.button.is_some() && named_by(i).is_empty()).id.0;
    let c_copy = only(&|i| i.button.is_some() && named_by(i).len() == 1);
    let a_copy = only(&|i| named_by(i).len() == 4);
    let host_copy = only(&|i| i.text_frame().is_some()).text_frame().unwrap().story;
    let anchor_copy = d.story(host_copy).unwrap().anchors[0].id;
    assert!(![m, b, c, anchor].iter().any(|old| [m_copy, b_copy, c_copy.id.0, anchor_copy].contains(old)), "the copies have ids of their own");

    assert_eq!(named_by(a_copy), [b_copy, c_copy.id.0, m_copy, anchor_copy], "the copy acts on the copies");
    assert_eq!(named_by(c_copy), [b_copy], "so does the copy of the button anchored in text");
    assert_eq!(named_by(item(a)), [b, c, m, anchor], "the original keeps its targets");
    assert_eq!(named_by(item(c)), [b]);
}

/// Each record of a data merge gets its own copies of the template, so a copied button acts on its own record's
/// copies.
#[test]
fn data_merge_points_each_records_actions_at_its_own_copies() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    let b = frame(&mut s, 300.0);
    s.execute("button.set", &json!({"ids": [b], "action": "firstPage"})).unwrap();
    let a = frame(&mut s, 400.0);
    s.execute("button.addAction", &json!({"ids": [a], "action": "showHide", "targets": [{"id": b, "show": false}]})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 200, 300, 260], "content": "text", "text": ""})).unwrap();
    s.execute("data.source.select", &json!({"bytes": "TmFtZQpBZGEKR3JhY2UK", "name": "people.csv"})).unwrap();
    s.execute("data.placeholder.add", &json!({"field": "Name"})).unwrap();
    let merged = s.execute("data.merge", &json!({})).unwrap();
    assert_eq!(merged["records"], 2);

    let d = &s.doc().unwrap().doc;
    let buttons: Vec<&designcraft_doc::Item> = d.placed_items().into_iter().filter(|i| i.button.is_some()).collect();
    let on_page = |pick: &dyn Fn(&designcraft_doc::Item) -> bool, page: usize| {
        let found: Vec<u64> = buttons.iter().filter(|i| pick(i) && d.page_of_placed_item(i.id) == Some(page)).map(|i| i.id.0).collect();
        assert_eq!(found.len(), 1, "one per record");
        found[0]
    };
    for page in 0..2 {
        let shower = on_page(&|i| !named_by(i).is_empty(), page);
        let target = on_page(&|i| named_by(i).is_empty(), page);
        let item = d.placed_items().into_iter().find(|i| i.id.0 == shower).unwrap();
        assert_eq!(named_by(item), [target], "record {page} acts on its own copy");
    }
}

/// An edit checks what it gives and keeps the rest as stored: a destination whose anchor is gone and a state action
/// whose object is gone still take a new zoom or loop setting.
#[test]
fn an_action_whose_target_is_gone_can_still_be_edited() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let host = s.execute("frame.create", &json!({"rect": [72, 200, 300, 300], "content": "text", "text": "Host"})).unwrap();
    s.execute("text.select", &json!({"story": host["story"], "anchor": 4, "focus": 4})).unwrap();
    let anchor = s.execute("anchor.create", &json!({"name": "Top"})).unwrap()["id"].as_u64().unwrap();
    let parts = [frame(&mut s, 72.0), frame(&mut s, 144.0)];
    let m = s.execute("states.create", &json!({"ids": parts})).unwrap()["id"].as_u64().unwrap();
    let b = frame(&mut s, 400.0);
    s.execute("button.addAction", &json!({"ids": [b], "action": "destination", "anchor": anchor})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "nextState", "object": m})).unwrap();
    s.execute("edit.clear", &json!({"ids": [host["id"], m]})).unwrap();
    let issues = s.execute("button.issues", &json!({"target": "preview"})).unwrap();
    assert_eq!(issues.as_array().unwrap().iter().filter(|i| i["reason"] == "broken").count(), 2, "{issues}");

    s.execute("button.editAction", &json!({"id": b, "index": 0, "zoom": "fitPage"})).unwrap();
    s.execute("button.editAction", &json!({"id": b, "index": 1, "wrap": true})).unwrap();
    let actions = button(&mut s, b)["events"][0]["actions"].clone();
    assert_eq!((actions[0]["action"]["anchor"].as_u64(), &actions[0]["action"]["zoom"]), (Some(anchor), &json!("fitPage")), "{actions}");
    assert_eq!((actions[1]["action"]["object"].as_u64(), &actions[1]["action"]["wrap"]), (Some(m), &json!(true)), "{actions}");
    // The stored anchor resent unchanged is no change; another anchor that doesn't exist is refused.
    s.execute("button.editAction", &json!({"id": b, "index": 0, "anchor": anchor, "zoom": "fitWidth"})).unwrap();
    assert!(s.execute("button.editAction", &json!({"id": b, "index": 0, "anchor": anchor + 7})).is_err(), "a given anchor is checked");
}

/// Buttons that show and hide each other hold one list together, each without itself, and edit it as one.
#[test]
fn buttons_that_name_each_other_edit_their_shared_list_together() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let (a, b, c) = (frame(&mut s, 72.0), frame(&mut s, 200.0), frame(&mut s, 300.0));
    s.execute("button.set", &json!({"ids": [a, b, c], "action": "firstPage"})).unwrap();
    let targets = json!([{"id": a, "show": false}, {"id": c, "show": true}, {"id": b, "show": false}]);
    s.execute("button.addAction", &json!({"ids": [a, b], "action": "showHide", "targets": targets})).unwrap();
    let shows = |s: &mut Session, id: u64| -> Vec<u64> {
        let actions = button(s, id)["events"][0]["actions"].clone();
        let show = actions.as_array().unwrap().iter().find(|e| e["action"]["kind"] == "showHide").unwrap()["action"]["targets"].clone();
        show.as_array().unwrap().iter().map(|t| t["id"].as_u64().unwrap()).collect()
    };
    assert_eq!((shows(&mut s, a), shows(&mut s, b)), (vec![c, b], vec![a, c]), "each leaves itself out");

    s.execute("button.editAction", &json!({"ids": [a, b], "index": 1, "enabled": false})).unwrap();
    s.execute("button.moveAction", &json!({"ids": [a, b], "from": 1, "to": 0})).unwrap();
    assert_eq!((shows(&mut s, a), shows(&mut s, b)), (vec![c, b], vec![a, c]), "the edits keep each button's own targets");
    for id in [a, b] {
        assert_eq!(events(&mut s, id)[0].1, [("showHide".to_string(), false), ("goToFirstPage".to_string(), true)]);
    }
    s.execute("button.removeAction", &json!({"ids": [a, b], "index": 0})).unwrap();
    assert_eq!(kinds(&events(&mut s, a), "releaseOrTap"), ["goToFirstPage"]);
    assert_eq!(kinds(&events(&mut s, b), "releaseOrTap"), ["goToFirstPage"]);

    // Lists that differ by more than the button itself are still refused.
    s.execute("button.addAction", &json!({"ids": [a], "action": "showHide", "targets": [{"id": c}]})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "showHide", "targets": [{"id": a}]})).unwrap();
    assert!(s.execute("button.removeAction", &json!({"ids": [a, b], "index": 1})).is_err());
}

/// Buttons on parent pages are listed with the others.
#[test]
fn the_button_list_holds_buttons_on_parent_pages() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let on_parent =
        s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [10, 50, 30, 70]})).unwrap()["id"].as_u64().unwrap();
    s.execute("button.set", &json!({"ids": [on_parent], "action": "nextPage"})).unwrap();
    assert_eq!(kinds(&events(&mut s, on_parent), "releaseOrTap"), ["goToNextPage"]);
}

/// Frames on the page, on a parent page, anchored in text and anchored in a table cell. `before_anchoring` sees them
/// while all four are still on spreads.
fn frames_in_every_place(s: &mut Session, before_anchoring: impl Fn(&mut Session, [u64; 4])) -> [u64; 4] {
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let story = s.execute("frame.create", &json!({"rect": [72, 200, 400, 600], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Before after"})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].clone();
    let [page, text, cell] = [72.0, 140.0, 210.0].map(|x| frame(s, x));
    let parent = json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 72, 100, 100]});
    let parent = s.execute("frame.create", &parent).unwrap()["id"].as_u64().unwrap();
    let ids = [page, parent, text, cell];
    before_anchoring(s, ids);
    s.execute("anchored.insert", &json!({"ids": [text], "story": story, "pos": 0})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [cell], "story": story, "table": table, "row": 1, "col": 0, "pos": 0})).unwrap();
    ids
}

/// The form fields the document holds on `ids`, in that order.
fn form_fields(s: &Session, ids: &[u64]) -> Vec<designcraft_doc::FormField> {
    let items = s.doc().unwrap().doc.placed_items();
    ids.iter().filter_map(|id| items.iter().find(|it| it.id.0 == *id)?.form_field.clone()).collect()
}

/// Form fields on parent pages and in text are listed with the others.
#[test]
fn the_form_field_list_holds_fields_on_parent_pages_and_in_text() {
    let mut s = Session::new();
    let mut ids = frames_in_every_place(&mut s, |s, ids| {
        s.execute("form.set", &json!({"ids": ids, "kind": "textField", "name": "Email"})).unwrap();
    });
    let list = s.execute("form.list", &json!({})).unwrap();
    let mut listed: Vec<u64> = list.as_array().unwrap().iter().map(|f| f["id"].as_u64().unwrap()).collect();
    listed.sort_unstable();
    ids.sort_unstable();
    assert_eq!(listed, ids, "each field once: {list}");
}

/// `form.set` makes and changes fields wherever `form.list` finds them, and `form.clear` takes them away.
#[test]
fn form_fields_on_parent_pages_and_in_text_are_set_and_cleared() {
    let mut s = Session::new();
    let ids = frames_in_every_place(&mut s, |_, _| {});
    s.execute("form.set", &json!({"ids": ids, "kind": "textField", "name": "Email"})).unwrap();
    let made = form_fields(&s, &ids);
    assert_eq!(made.len(), ids.len(), "each frame becomes a field: {made:?}");
    s.execute("form.set", &json!({"ids": ids, "kind": "textField", "value": "Ada"})).unwrap();
    let changed = form_fields(&s, &ids);
    assert_eq!(changed.len(), ids.len(), "each frame stays a field: {changed:?}");
    for (before, after) in made.iter().zip(&changed) {
        assert_eq!((after.name.as_str(), after.value.as_str()), (before.name.as_str(), "Ada"));
    }
    s.execute("form.clear", &json!({"ids": ids})).unwrap();
    assert!(form_fields(&s, &ids).is_empty());
}

/// Nests `id` in more groups than the walks over placed items follow, and returns the outermost group.
fn nest_deep(s: &mut Session, id: u64) -> u64 {
    const LEVELS: usize = 80;
    let mut group = id;
    for _ in 0..LEVELS {
        let other = frame(s, 72.0);
        group = s.execute("object.group", &json!({"ids": [group, other]})).unwrap()["id"].as_u64().unwrap();
    }
    group
}

/// A frame in groups in groups is set, listed, counted among the taken names and cleared as one on the page is.
#[test]
fn form_commands_reach_a_field_nested_deep_in_groups() {
    let field = |s: &Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().form_field.clone();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let deep = frame(&mut s, 72.0);
    nest_deep(&mut s, deep);

    let set = s.execute("form.set", &json!({"ids": [deep], "kind": "textField"})).unwrap();
    assert_eq!(set["fields"], 1, "{set}");
    let made = field(&s, deep).expect("the deep frame becomes a field");
    let list = s.execute("form.list", &json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|f| f["id"] == deep), "the deep field is listed: {list}");

    let top = frame(&mut s, 200.0);
    s.execute("form.set", &json!({"ids": [top], "kind": "textField"})).unwrap();
    assert_ne!(field(&s, top).unwrap().name, made.name, "a default name is one the deep field doesn't have");

    s.execute("form.clear", &json!({"ids": [deep]})).unwrap();
    assert!(field(&s, deep).is_none(), "the deep frame is a plain object again");
}

/// A field anchored in text deeper in groups than the form commands change is listed, and a call that names it fails
/// and changes none of the objects it names.
#[test]
fn form_commands_refuse_a_field_anchored_too_deep_in_groups() {
    let anchored = |s: &Session, id: u64| s.doc().unwrap().doc.anchored_item(designcraft_doc::ItemId(id)).unwrap().form_field.clone();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let story = s.execute("frame.create", &json!({"rect": [72, 200, 400, 600], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    let (shallow, deep) = (frame(&mut s, 200.0), frame(&mut s, 72.0));
    s.execute("form.set", &json!({"ids": [shallow, deep], "kind": "textField", "value": "Ada"})).unwrap();
    let group = nest_deep(&mut s, deep);
    s.execute("anchored.insert", &json!({"ids": [group], "story": story, "pos": 0})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let (on_page, in_text) = (form_fields(&s, &[shallow]), anchored(&s, deep));
    assert!(on_page.len() == 1 && in_text.is_some(), "both are fields: {on_page:?} {in_text:?}");
    let list = s.execute("form.list", &json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|f| f["id"] == deep), "the deep field is listed: {list}");

    let clear = s.execute("form.clear", &json!({"ids": [shallow, deep]}));
    assert!(clear.is_err(), "form.clear: {clear:?}");
    assert_eq!((form_fields(&s, &[shallow]), anchored(&s, deep)), (on_page, in_text.clone()), "both stay fields");
    let set = s.execute("form.set", &json!({"ids": [deep], "kind": "textField", "value": "Grace"}));
    assert!(set.is_err(), "form.set: {set:?}");
    assert_eq!(anchored(&s, deep), in_text, "the deep field keeps its value");
}

/// A call that names an id the document doesn't have fails and changes none of the objects it names, in any order.
#[test]
fn form_commands_that_name_a_gone_id_change_nothing() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let field = frame(&mut s, 72.0);
    s.execute("form.set", &json!({"ids": [field], "kind": "textField", "value": "Ada"})).unwrap();
    let before = form_fields(&s, &[field]);
    assert_eq!(before.len(), 1, "the frame is a field: {before:?}");
    // With an object selected, only the command itself checks the ids it is given.
    s.execute("selection.set", &json!({"ids": [field]})).unwrap();
    let gone = field + 1000;
    for ids in [[field, gone], [gone, field]] {
        let set = s.execute("form.set", &json!({"ids": ids, "kind": "textField", "value": "Grace"}));
        assert!(set.is_err(), "form.set {ids:?}: {set:?}");
        assert_eq!(form_fields(&s, &[field]), before, "form.set {ids:?} leaves the field as it was");
        let clear = s.execute("form.clear", &json!({"ids": ids}));
        assert!(clear.is_err(), "form.clear {ids:?}: {clear:?}");
        assert_eq!(form_fields(&s, &[field]), before, "form.clear {ids:?} leaves the field as it was");
    }
}

/// A record preview can hold objects in text that the template doesn't have. A command that names one is refused and the
/// preview stays; one that names an object in the template's text ends the preview and changes that object.
#[test]
fn a_command_refused_an_object_only_the_record_preview_has_leaves_the_preview() {
    const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGPYYqPxHwAE2AIYBVnQbwAAAABJRU5ErkJggg==";
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("pixel.png"), designcraft_engine::cmd::base64_decode(PIXEL)).unwrap();
    std::fs::write(temp.path().join("cards.csv"), "Name,@Photo\nAda,pixel.png\n").unwrap();
    let in_text = |d: &designcraft_doc::Document| -> Vec<u64> { d.anchored_items().iter().map(|(_, it)| it.id.0).collect() };
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("data.source.select", &json!({"path": temp.path().join("cards.csv")})).unwrap();
    let host = json!({"rect": [72, 200, 400, 600], "content": "text", "text": "<<Photo>>"});
    let story = s.execute("frame.create", &host).unwrap()["story"].as_u64().unwrap();
    let field = frame(&mut s, 72.0);
    s.execute("form.set", &json!({"ids": [field], "kind": "textField", "value": "Ada"})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [field], "story": story, "pos": 0})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.execute("data.preview", &json!({"record": 1})).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(in_text(st.preview_stash.as_ref().unwrap()), [field], "the template's text holds the field alone");
    let placed: Vec<u64> = in_text(&st.doc).into_iter().filter(|id| *id != field).collect();
    assert_eq!(placed.len(), 1, "the record places its image in the text: {placed:?}");

    for (cmd, params) in [
        ("form.set", json!({"ids": placed, "kind": "textField"})),
        ("form.clear", json!({"ids": placed})),
        ("button.set", json!({"ids": placed, "action": "nextPage"})),
    ] {
        let refused = s.execute(cmd, &params);
        assert!(refused.is_err(), "{cmd}: {refused:?}");
        assert!(s.doc().unwrap().preview_stash.is_some(), "{cmd}: the preview stays");
    }

    s.execute("form.set", &json!({"ids": [field], "kind": "textField", "value": "Grace"})).unwrap();
    let st = s.doc().unwrap();
    assert!(st.preview_stash.is_none(), "an edit ends the preview");
    assert_eq!(in_text(&st.doc), [field], "the template is back");
    assert_eq!(form_fields(&s, &[field])[0].value, "Grace");
}

/// Fields of one name are one field in a PDF, so a default name is one that no other field has, wherever that field is.
#[test]
fn a_default_field_name_is_free_on_parent_pages_and_in_text_too() {
    let mut s = Session::new();
    let [page, elsewhere @ ..] = frames_in_every_place(&mut s, |_, _| {});
    for other in elsewhere {
        s.execute("form.set", &json!({"ids": [other], "kind": "textField"})).unwrap();
        s.execute("form.set", &json!({"ids": [page], "kind": "textField"})).unwrap();
        let named = form_fields(&s, &[page, other]);
        assert!(matches!(&named[..], [a, b] if a.name != b.name), "{named:?}");
        s.execute("form.clear", &json!({"ids": [page, other]})).unwrap();
    }
}

/// A document made from a history state counts its own ids: raising its floor leaves the source's alone.
#[test]
fn a_document_made_from_history_has_its_own_id_floor() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    frame(&mut s, 72.0);
    s.execute("edit.history.newDocument", &json!({"index": 1})).unwrap();
    let docs = s.documents();
    assert_eq!(docs.len(), 2, "the source and the new document");
    let (source, made) = (&docs[0].doc, &docs[1].doc);
    let above = source.id_base() + 1000;
    made.id_floor.raise(above);
    assert!(source.id_base() < above, "the new document's floor is not the source's");
}

/// The objects the Show/Hide and state actions of button `id` name.
fn named_objects(s: &mut Session, id: u64) -> Vec<u64> {
    let b = button(s, id);
    let actions = b["events"].as_array().unwrap().iter().flat_map(|e| e["actions"].as_array().unwrap().clone());
    actions
        .flat_map(|a| match a["action"]["targets"].as_array() {
            Some(targets) => targets.iter().map(|t| t["id"].as_u64().unwrap()).collect(),
            None => vec![a["action"]["object"].as_u64().unwrap()],
        })
        .collect()
}

/// A parent item's override on a page is what the buttons on that page name, in whatever order and in how many
/// steps the button and what it names were overridden.
#[test]
fn buttons_name_the_overrides_on_their_page_whatever_the_order() {
    fn on_parent(s: &mut Session, parent: usize, x: f64, y: f64) -> u64 {
        let p = json!({"spread": {"kind": "parent", "index": parent}, "rect": [x, y, x + 30.0, y + 30.0]});
        s.execute("frame.create", &p).unwrap()["id"].as_u64().unwrap()
    }
    // The copies on `page` of the parent items `ids`, in that order.
    fn override_on(s: &mut Session, page: usize, ids: &[u64]) -> Vec<u64> {
        s.execute("layout.overrideParentItems", &json!({"page": page, "ids": ids})).unwrap();
        ids.iter().map(|id| copy_on(s, page, *id).unwrap()).collect()
    }
    fn copy_on(s: &Session, page: usize, id: u64) -> Option<u64> {
        let d = &s.doc().unwrap().doc;
        let mut copies = d.all_items().into_iter().filter(|i| d.item(*i).unwrap().overrides.is_some_and(|o| o.0 == id));
        copies.find(|i| d.page_of_item(*i) == Some(page)).map(|i| i.0)
    }
    // On the second page of the parent: `go` names `near`, `inner` (in a group with a button before it), a
    // multi-state object and `far`, on a parent the pages don't show.
    for facing in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 5, "facingPages": facing})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let left = if facing { 612.0 } else { 0.0 };
        let [go, near, first, inner, one, two] = [60.0, 100.0, 140.0, 180.0, 220.0, 260.0].map(|x| on_parent(&mut s, 0, left + x, 72.0));
        let far = on_parent(&mut s, 1, left + 60.0, 72.0);
        s.execute("button.set", &json!({"ids": [near, first, inner, far], "action": "firstPage"})).unwrap();
        let group = s.execute("object.group", &json!({"ids": [first, inner]})).unwrap()["id"].as_u64().unwrap();
        let states = s.execute("states.create", &json!({"ids": [one, two]})).unwrap()["id"].as_u64().unwrap();
        let show = |ids: &[u64]| ids.iter().map(|id| json!({"id": id, "show": true})).collect::<Vec<_>>();
        s.execute("button.set", &json!({"ids": [go], "action": "showHide", "targets": show(&[near, inner, far])})).unwrap();
        s.execute("button.addAction", &json!({"ids": [go], "event": "rollOver", "action": "nextState", "object": states})).unwrap();
        // The second object in the group copied to `page`.
        let inside = |s: &Session, page: usize| {
            let d = &s.doc().unwrap().doc;
            d.item(designcraft_doc::ItemId(copy_on(s, page, group).unwrap())).unwrap().children()[1].id.0
        };

        let all = [near, group, states];
        let steps: [&[&[u64]]; 4] =
            [&[&[near], &[group, states], &[go]], &[&[go], &[near], &[group], &[states]], &[&[go, near, group, states]], &[&all, &[go]]];
        // Pages 1, 3 and 5 show the parent's right page (its only one without facing pages).
        for steps in steps {
            for page in [0, 2] {
                for ids in steps {
                    override_on(&mut s, page, ids);
                }
            }
            for page in [0, 2] {
                let [button, near, states] = [go, near, states].map(|id| copy_on(&s, page, id).unwrap());
                // An object inside the group is known only when its copy was made in the button's step.
                let member = if steps.len() == 1 { inside(&s, page) } else { inner };
                let expected = [near, member, far, states];
                assert_eq!(named_objects(&mut s, button), expected, "facing {facing}, page {page}, {steps:?}");
            }
            assert_eq!(named_objects(&mut s, go), [near, inner, far, states], "the parent's button keeps its own");
            for page in [0, 2] {
                s.execute("layout.removeOverrides", &json!({"page": page})).unwrap();
            }
        }

        // With the overrides removed, a new override of the button names the parent items again; Undo of the step that
        // overrides what it names takes the names back too.
        let [button] = override_on(&mut s, 4, &[go])[..] else { panic!() };
        assert_eq!(named_objects(&mut s, button), [near, inner, far, states]);
        let [copy] = override_on(&mut s, 4, &[near])[..] else { panic!() };
        assert_eq!(named_objects(&mut s, button), [copy, inner, far, states]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(named_objects(&mut s, button), [near, inner, far, states]);
        s.execute("edit.redo", &json!({})).unwrap();

        // A page's own button that names both the parent item and its override names it once.
        let own = s.execute("frame.create", &json!({"spread": {"kind": "doc", "index": s.doc().unwrap().doc.page_loc(4).unwrap().0}, "rect": [left + 72.0, 300, left + 100.0, 330]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.doc().unwrap().doc.page_of_item(designcraft_doc::ItemId(own)), Some(4));
        s.execute("button.set", &json!({"ids": [own], "action": "showHide", "targets": show(&[inner, near, copy])})).unwrap();
        override_on(&mut s, 4, &[group]);
        assert_eq!(named_objects(&mut s, own), [inner, copy], "facing {facing}");
        // It stays when the overrides go, and names the parent items that show again.
        s.execute("layout.removeOverrides", &json!({"page": 4})).unwrap();
        assert_eq!(named_objects(&mut s, own), [inner, near], "facing {facing}");
    }
}

/// An object released from text, or from a table cell, is still the one that a button, a hyperlink and an article name;
/// so it is after Undo and Redo. One that shares its id with another object gets an id of its own.
#[test]
fn a_released_object_keeps_what_names_it() {
    use designcraft_doc::{HyperlinkSource, ItemId};
    for in_cell in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [72, 200, 400, 600], "content": "text"})).unwrap()["story"].as_u64().unwrap();
        s.execute("text.insert", &json!({"text": "Before after"})).unwrap();
        let mut place = json!({"story": host});
        if in_cell {
            let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].clone();
            (place["table"], place["row"], place["col"]) = (table, json!(1), json!(0));
        }
        let [go, target] = [72.0, 200.0].map(|x| frame(&mut s, x));
        s.execute("button.set", &json!({"ids": [target], "action": "firstPage"})).unwrap();
        s.execute("button.set", &json!({"ids": [go], "action": "showHide", "targets": [{"id": target, "show": false}]})).unwrap();
        s.doc_mut().unwrap().selection = designcraft_doc::Selection::items(vec![ItemId(target)]);
        s.execute("hyperlink.create", &json!({"url": "https://example.com"})).unwrap();
        s.execute("article.new", &json!({"name": "Story", "ids": [target]})).unwrap();
        let mut insert = place.clone();
        (insert["ids"], insert["pos"]) = (json!([target]), json!(0));
        s.execute("anchored.insert", &insert).unwrap();

        let mut release = place.clone();
        release["index"] = json!(0);
        let released = s.execute("anchored.release", &release).unwrap()["id"].as_u64().unwrap();
        for step in ["release", "undo", "redo"] {
            if step != "release" {
                s.execute(&format!("edit.{step}"), &json!({})).unwrap();
            }
            assert_eq!(named_objects(&mut s, go), [released], "in a cell: {in_cell}, {step}");
            // In text the button has no place in a PDF; what it names is there all the same.
            let issues = s.execute("button.issues", &json!({})).unwrap();
            assert!(issues.as_array().unwrap().iter().all(|i| i["reason"] != "broken"), "in a cell: {in_cell}, {step}: {issues}");
            let d = &s.doc().unwrap().doc;
            assert_eq!(d.item(ItemId(released)).is_some(), step != "undo", "in a cell: {in_cell}, {step}");
            assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Item { id: ItemId(released) }, "in a cell: {in_cell}, {step}");
            assert_eq!(d.articles[0].items, [ItemId(released)], "in a cell: {in_cell}, {step}");
            d.check().unwrap();
        }

        s.execute("edit.undo", &json!({})).unwrap();
        s.edit(|d, _| {
            d.update_placed_items(|it| it.id.0 == go, |it| it.id = ItemId(released));
            Ok(())
        })
        .unwrap();
        let own = s.execute("anchored.release", &release).unwrap()["id"].as_u64().unwrap();
        assert_ne!(own, released, "another object has that id");
    }
}

/// The files that the actions of every button in `d`, saved at `path`, name, in a fixed order.
fn files_named(d: &designcraft_doc::Document, path: &std::path::Path) -> Vec<(u64, std::path::PathBuf)> {
    use designcraft_doc::ButtonAction as A;
    let mut out = Vec::new();
    for it in d.placed_items() {
        for entry in it.button.iter().flat_map(|b| &b.events).flat_map(|e| &e.actions) {
            let (A::OpenFile { path: file } | A::GoToDestination { document: file, .. }) = &entry.action else { continue };
            out.push((it.id.0, lexical(&path.parent().unwrap().join(file))));
        }
    }
    out.sort();
    out
}

/// Save As to another folder and Save a Copy leave every button action naming the file it named, wherever the button
/// is; so do Undo and Redo across the Save As, and a save that fails changes nothing.
#[test]
fn a_document_saved_in_another_folder_names_the_same_files() {
    let temp = tempfile::tempdir().unwrap();
    let at = |rel: &str| temp.path().join(rel);
    for dir in ["a", "b/deep", "copies"] {
        std::fs::create_dir_all(at(dir)).unwrap();
    }
    let load = |path: &std::path::Path| designcraft_format::load(&std::fs::read(path).unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let story = s.execute("frame.create", &json!({"rect": [72, 200, 400, 600], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Before after"})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].clone();
    let first = at("a/first.designcraft");
    let early = frame(&mut s, 20.0);
    s.execute("button.set", &json!({"ids": [early], "action": "openFile", "path": at("a/early.pdf")})).unwrap();
    s.execute("file.saveAs", &json!({"path": first})).unwrap();
    assert_eq!(files_named(&s.doc().unwrap().doc, &first)[0].1, at("a/early.pdf"), "the first save");

    // On the page, on a parent page, in text, in a table cell and in a state that isn't shown.
    let [page, text, cell, shown, hidden] = [72.0, 140.0, 210.0, 280.0, 350.0].map(|x| frame(&mut s, x));
    let parent = json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 72, 100, 100]});
    let parent = s.execute("frame.create", &parent).unwrap()["id"].as_u64().unwrap();
    for (n, id) in [page, text, cell, hidden, parent].into_iter().enumerate() {
        let target = json!({"ids": [id], "action": "destination", "document": format!("target{n}.designcraft"), "anchorName": "Intro"});
        s.execute("button.set", &target).unwrap();
        s.execute("button.addAction", &json!({"ids": [id], "action": "openFile", "path": format!("../docs/{n}.pdf")})).unwrap();
    }
    s.execute("anchored.insert", &json!({"ids": [text], "story": story, "pos": 0})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [cell], "story": story, "table": table, "row": 1, "col": 0, "pos": 0})).unwrap();
    s.execute("states.create", &json!({"ids": [shown, hidden]})).unwrap();
    let named = files_named(&s.doc().unwrap().doc, &first);
    assert_eq!(named.len(), 11, "{named:?}");

    // The same folder: the paths stay as they are.
    let relative = |s: &mut Session| button(s, page)["events"].clone();
    let stored = relative(&mut s);
    s.execute("file.saveAs", &json!({"path": at("a/second.designcraft")})).unwrap();
    assert_eq!(relative(&mut s), stored);

    // A failed save, then a copy: the open document keeps its paths.
    let before = s.doc().unwrap().doc.clone();
    std::fs::create_dir_all(at("b/taken.designcraft/x")).unwrap();
    assert!(s.execute("file.saveAs", &json!({"path": at("b/taken.designcraft")})).is_err());
    let copy = at("copies/copy.designcraft");
    s.execute("file.saveACopy", &json!({"path": copy})).unwrap();
    assert_eq!(files_named(&load(&copy), &copy), named, "the copy");
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "the open document is as it was");

    // Two steps back, one of them undone, then Save As: every state names the same files.
    s.execute("button.addAction", &json!({"ids": [page], "action": "openFile", "path": "late.pdf"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [page], "action": "openFile", "path": "later.pdf"})).unwrap();
    let later = files_named(&s.doc().unwrap().doc, &first);
    s.execute("edit.undo", &json!({})).unwrap();
    let late = files_named(&s.doc().unwrap().doc, &first);
    assert_eq!((late.len(), later.len()), (12, 13));
    let moved = at("b/deep/moved.designcraft");
    s.execute("file.saveAs", &json!({"path": moved})).unwrap();
    assert_eq!(files_named(&load(&moved), &moved), late, "the file");
    assert!(!s.doc().unwrap().is_dirty());
    for (step, expected) in [("undo", &named), ("redo", &late), ("redo", &later), ("undo", &late)] {
        s.execute(&format!("edit.{step}"), &json!({})).unwrap();
        assert_eq!(&files_named(&s.doc().unwrap().doc, &moved), expected, "{step}");
    }
    // And back to the first folder, from a state Undo brought back.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("file.saveAs", &json!({"path": first})).unwrap();
    assert_eq!(files_named(&s.doc().unwrap().doc, &first), named);
    assert_eq!(relative(&mut s), stored);
}

/// Objects copied before a Save As to another folder and pasted after it, and those placed from a snippet or a library
/// into a document in another folder, name the files they named.
#[test]
fn clippings_and_snippets_name_the_same_files_from_another_folder() {
    let temp = tempfile::tempdir().unwrap();
    let at = |rel: &str| temp.path().join(rel);
    std::fs::create_dir_all(at("a")).unwrap();
    std::fs::create_dir_all(at("b")).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("file.saveAs", &json!({"path": at("a/a.designcraft")})).unwrap();
    let [b, other] = [72.0, 200.0].map(|x| frame(&mut s, x));
    s.execute("button.set", &json!({"ids": [other], "action": "firstPage"})).unwrap();
    s.execute("button.set", &json!({"ids": [b], "action": "openFile", "path": "x.pdf"})).unwrap();
    s.execute("button.addAction", &json!({"ids": [b], "action": "showHide", "targets": [{"id": other, "show": true}]})).unwrap();
    s.execute("selection.set", &json!({"ids": [b]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let snippet = s.execute("snippet.export", &json!({})).unwrap()["base64"].clone();
    let moved = at("b/b.designcraft");
    s.execute("file.saveAs", &json!({"path": moved})).unwrap();

    let named = |s: &Session, id: u64| {
        let files = files_named(&s.doc().unwrap().doc, &moved);
        files.into_iter().filter(|(i, _)| *i == id).map(|(_, f)| f).collect::<Vec<_>>()
    };
    let pasted = s.execute("edit.paste", &json!({})).unwrap()["ids"][0].as_u64().unwrap();
    assert_eq!(named(&s, pasted), [at("a/x.pdf")], "pasted");
    let targets = button(&mut s, pasted)["events"][0]["actions"][1]["action"]["targets"].clone();
    assert_eq!(targets[0]["id"], other, "an object left behind in the same document stays named");
    let placed = s.execute("snippet.place", &json!({"base64": snippet})).unwrap()["ids"][0].as_u64().unwrap();
    assert_eq!(named(&s, placed), [at("a/x.pdf")], "placed from the snippet");
}

/// However a button comes into a document, the files its actions name are stored as that document stores a file chosen
/// there: relative to its folder, or in full while it was never saved. A relative path from a document that was never
/// saved stays as typed.
#[test]
fn a_button_that_comes_in_stores_paths_as_the_document_does() {
    use designcraft_doc::{ButtonAction as A, ItemId, Selection, StoryId, TextSel};
    let entries = [
        "snippet.place",
        "library.place",
        "conveyor.place",
        "edit.paste",
        "edit.pasteInPlace",
        "text",
        "edit.pasteInto",
        "layout.pages.moveToDocument",
        "layout.pages.copyFromDocument",
        "file.place",
    ];
    for (entry, saved, target) in entries
        .into_iter()
        .flat_map(|e| [true, false].into_iter().flat_map(move |saved| ["same folder", "other folder", "never saved"].map(move |t| (e, saved, t))))
    {
        // Only a file can be placed.
        if entry == "file.place" && !saved {
            continue;
        }
        let label = format!("{entry}, source saved: {saved}, target: {target}");
        let temp = tempfile::tempdir().unwrap();
        let at = |rel: &str| temp.path().join(rel);
        std::fs::create_dir_all(at("a")).unwrap();
        std::fs::create_dir_all(at("b")).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let source = at("a/source.designcraft");
        if saved {
            s.execute("file.saveAs", &json!({"path": source})).unwrap();
        }
        let b = frame(&mut s, 72.0);
        let to = json!({"ids": [b], "action": "destination", "document": "docs/t.designcraft", "anchorName": "Intro"});
        s.execute("button.set", &to).unwrap();
        s.execute("button.addAction", &json!({"ids": [b], "action": "openFile", "path": "docs/x.pdf"})).unwrap();
        s.execute("button.addAction", &json!({"ids": [b], "action": "openFile", "path": at("a/full.pdf")})).unwrap();
        if saved {
            s.execute("file.save", &json!({})).unwrap();
        }
        s.doc_mut().unwrap().selection = Selection::items(vec![ItemId(b)]);
        let snippet = s.execute("snippet.export", &json!({})).unwrap()["base64"].clone();
        s.execute("library.new", &json!({})).unwrap();
        s.execute("library.add", &json!({"name": "Go"})).unwrap();
        s.execute("conveyor.collect", &json!({})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();

        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        if target != "never saved" {
            let folder = if target == "same folder" { "a" } else { "b" };
            s.execute("file.saveAs", &json!({"path": at(folder).join("target.designcraft")})).unwrap();
        }
        match entry {
            "snippet.place" => s.execute(entry, &json!({"base64": snippet})),
            "library.place" => s.execute(entry, &json!({"index": 0})),
            "text" => {
                let host = s.execute("frame.create", &json!({"rect": [72, 200, 400, 600], "content": "text", "text": "Host"})).unwrap();
                let story = StoryId(host["story"].as_u64().unwrap());
                s.doc_mut().unwrap().selection = Selection::text(TextSel { story, anchor: 0, focus: 0, frame: None, cell: None });
                s.execute("edit.paste", &json!({}))
            }
            "edit.pasteInto" => {
                let into = frame(&mut s, 300.0);
                s.doc_mut().unwrap().selection = Selection::items(vec![ItemId(into)]);
                s.execute(entry, &json!({}))
            }
            "layout.pages.moveToDocument" => {
                s.set_active(0);
                let moved = s.execute(entry, &json!({"pages": [0], "document": 1}));
                s.set_active(1);
                moved
            }
            "layout.pages.copyFromDocument" => s.execute(entry, &json!({"pages": [0], "document": 0})),
            "file.place" => s.execute(entry, &json!({"path": source})),
            _ => s.execute(entry, &json!({})),
        }
        .unwrap_or_else(|e| panic!("{label}: {e}"));

        let d = s.doc().unwrap().doc.clone();
        let actions = d.placed_items().into_iter().flat_map(|i| &i.button).flat_map(|b| &b.events).flat_map(|e| &e.actions);
        let stored: Vec<String> = actions
            .filter_map(|a| match &a.action {
                A::OpenFile { path } | A::GoToDestination { document: path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect();
        let named = |file: &str| match target {
            "same folder" => file.to_string(),
            "other folder" => format!("../a/{file}"),
            _ => at("a").join(file).to_string_lossy().into_owned(),
        };
        let relative = |file: &str| if saved { named(file) } else { file.to_string() };
        assert_eq!(stored, [relative("docs/t.designcraft"), relative("docs/x.pdf"), named("full.pdf")], "{label}");

        if matches!(entry, "snippet.place" | "library.place") {
            let pdf = s.execute("file.exportPdf", &json!({"media": true})).unwrap();
            let bytes = designcraft_engine::cmd::base64_decode(pdf["base64"].as_str().unwrap());
            let linked = String::from_utf8_lossy(&bytes).contains(&format!("({})", named("full.pdf")));
            let warned = pdf["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("Open File"));
            // A full path on this system has no form in a PDF.
            assert_eq!((linked, warned), (target != "never saved", target == "never saved"), "{label}: {}", pdf["warnings"]);
        }
    }
}

/// A button names the copy of a member of a parent's group when one step copied both. Copied in another step than the
/// group, it keeps naming the parent's member, which is reported.
#[test]
fn a_button_names_a_group_members_copy_only_when_one_step_copied_both() {
    use designcraft_doc::ItemId;
    for (states, group_first, together) in
        [false, true].into_iter().flat_map(|states| [(states, true, false), (states, false, false), (states, true, true)])
    {
        let label = format!("states: {states}, group first: {group_first}, together: {together}");
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let [go, a, b, c, e] = [60.0, 100.0, 140.0, 200.0, 240.0].map(|x| {
            let p = json!({"spread": {"kind": "parent", "index": 0}, "rect": [x, 72.0, x + 20.0, 92.0]});
            s.execute("frame.create", &p).unwrap()["id"].as_u64().unwrap()
        });
        let (target, other) = if states {
            let [first, second] = [[a, b], [c, e]].map(|ids| s.execute("states.create", &json!({"ids": ids})).unwrap()["id"].as_u64().unwrap());
            (first, second)
        } else {
            s.execute("button.set", &json!({"ids": [a, b], "action": "firstPage"})).unwrap();
            (a, b)
        };
        let naming = |id: u64, target: u64| {
            if states {
                json!({"ids": [id], "action": "nextState", "object": target})
            } else {
                json!({"ids": [id], "action": "showHide", "targets": [{"id": target, "show": true}]})
            }
        };
        s.execute("button.set", &naming(go, target)).unwrap();
        let group = s.execute("object.group", &json!({"ids": [target, other]})).unwrap()["id"].as_u64().unwrap();
        let steps: &[&[u64]] = match (together, group_first) {
            (true, _) => &[&[go, group]],
            (_, true) => &[&[group], &[go]],
            _ => &[&[go], &[group]],
        };
        for ids in steps {
            s.execute("layout.overrideParentItems", &json!({"page": 0, "ids": ids})).unwrap();
        }
        let copy_of = |s: &Session, id: u64| {
            let d = &s.doc().unwrap().doc;
            d.all_items().into_iter().find(|i| d.item(*i).unwrap().overrides == Some(ItemId(id))).unwrap()
        };
        let (button, copy) = (copy_of(&s, go).0, copy_of(&s, group));
        let member = s.doc().unwrap().doc.item(copy).unwrap().children()[0].id.0;
        assert_eq!(named_objects(&mut s, button), [if together { member } else { target }], "{label}");
        if !together {
            let issues = s.execute("button.issues", &json!({})).unwrap();
            assert!(issues.as_array().unwrap().iter().any(|i| i["id"] == button), "{label}: {issues}");
            let name = s.doc().unwrap().doc.item(ItemId(button)).unwrap().name.clone();
            let warnings = s.execute("file.exportPdf", &json!({"media": true})).unwrap()["warnings"].clone();
            let reported = |w: &Value| w.as_str().unwrap().contains(&format!("\"{name}\"")) && w.as_str().unwrap().contains("not exported to PDF");
            assert!(warnings.as_array().unwrap().iter().any(reported), "{label}: {warnings}");
        }

        // The page's own button names the member's copy: with the overrides removed that object is gone, and reported.
        let own = frame(&mut s, 500.0);
        s.execute("button.set", &naming(own, member)).unwrap();
        s.execute("layout.removeOverrides", &json!({"page": 0})).unwrap();
        assert_eq!(named_objects(&mut s, own), [member], "{label}, overrides removed");
        let issues = s.execute("button.issues", &json!({"target": "preview"})).unwrap();
        assert!(issues.as_array().unwrap().iter().any(|i| i["id"] == own && i["reason"] == "broken"), "{label}: {issues}");
    }
}

/// Undo states that share a spread or a story share its rewritten form after a Save As to another folder.
#[test]
fn undo_states_still_share_what_a_save_in_another_folder_rewrites() {
    use std::sync::Arc;
    let temp = tempfile::tempdir().unwrap();
    for dir in ["a", "b"] {
        std::fs::create_dir_all(temp.path().join(dir)).unwrap();
    }
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.execute("file.saveAs", &json!({"path": temp.path().join("a/a.designcraft")})).unwrap();
    let story = s.execute("frame.create", &json!({"rect": [72, 200, 400, 600], "content": "text", "text": "Host"})).unwrap()["story"].clone();
    let [page, text] = [72.0, 200.0].map(|x| frame(&mut s, x));
    s.execute("button.set", &json!({"ids": [page, text], "action": "openFile", "path": "x.pdf"})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [text], "story": story, "pos": 0})).unwrap();
    let other = json!({"spread": {"kind": "doc", "index": 1}, "rect": [72, 72, 100, 100]});
    for _ in 0..4 {
        s.execute("frame.create", &other).unwrap();
    }
    s.execute("file.saveAs", &json!({"path": temp.path().join("b/b.designcraft")})).unwrap();
    let steps = &s.doc().unwrap().history.undo;
    let [a, b] = [steps.len() - 1, steps.len() - 3].map(|i| steps[i].doc.clone());
    let sid = designcraft_doc::StoryId(story.as_u64().unwrap());
    let named = |d: &designcraft_doc::Document| files_named(d, &temp.path().join("b/b.designcraft"));
    assert_eq!(named(&a).iter().map(|(_, f)| f.clone()).collect::<Vec<_>>(), vec![temp.path().join("a/x.pdf"); 2]);
    assert!(Arc::ptr_eq(&a.spreads[0], &b.spreads[0]) && Arc::ptr_eq(a.stories.get(&sid).unwrap(), b.stories.get(&sid).unwrap()));
}
