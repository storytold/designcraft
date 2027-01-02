use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;

use super::*;
use crate::menus::{self, menu_enabled};

/// What the injected launcher was asked to open: (file, application).
type Launched = Rc<RefCell<Vec<(PathBuf, Option<PathBuf>)>>>;

fn png(w: u32) -> Vec<u8> {
    designcraft_render::Rendered { width: w, height: 4, pixels: vec![200u8; (w * 16) as usize] }.to_png()
}

/// An app whose launcher records instead of starting anything, and whose host knows two
/// applications for every file.
fn app() -> (DesignApp, Launched) {
    let launched: Launched = Rc::default();
    let seen = launched.clone();
    let services = crate::Services {
        launch: Some(Box::new(move |file: &Path, with: Option<&Path>| {
            seen.borrow_mut().push((file.to_path_buf(), with.map(Path::to_path_buf)));
            Ok(())
        })),
        applications: Some(Box::new(|_: &Path| {
            vec![
                AppChoice { name: "Painter".into(), path: PathBuf::from("/Applications/Painter.app") },
                AppChoice { name: "Viewer".into(), path: PathBuf::from("/Applications/Viewer.app") },
            ]
        })),
        ..Default::default()
    };
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({})).unwrap();
    (app, launched)
}

/// Places `file` (linked) and an embedded graphic; returns their frame ids.
fn place(app: &mut DesignApp, file: &Path) -> (u64, u64) {
    let linked = app.run("file.place", json!({"path": file.to_string_lossy(), "x": 10, "y": 10})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": []})).unwrap();
    let embedded = app
        .run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png(4)), "name": "inside.png", "x": 200, "y": 10}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    (linked, embedded)
}

fn select(app: &mut DesignApp, ids: &[u64]) {
    app.run("selection.set", json!({ "ids": ids })).unwrap();
}

/// Something `links.editWith` accepts as an application on this platform, in `dir`: an `.app`
/// bundle on macOS, an `.exe` on Windows, an executable file elsewhere.
fn application(dir: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        let app = dir.join("Painter.app");
        std::fs::create_dir(&app).unwrap();
        return app;
    }
    let app = dir.join(if cfg!(windows) { "Painter.exe" } else { "Painter" });
    std::fs::write(&app, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    app
}

fn same(a: &Path, b: &Path) -> bool {
    std::fs::canonicalize(a).unwrap() == std::fs::canonicalize(b).unwrap()
}

#[test]
fn edit_original_opens_the_selected_graphics_file_and_is_greyed_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let (mut app, launched) = app();
    let (linked, embedded) = place(&mut app, &file);

    select(&mut app, &[]);
    assert!(!menu_enabled(&app, EDIT_ORIGINAL), "nothing selected");
    assert!(!menu_enabled(&app, EDIT_WITH));
    assert!(app.run(EDIT_ORIGINAL, json!({})).is_err());
    select(&mut app, &[embedded]);
    assert!(!menu_enabled(&app, EDIT_ORIGINAL), "an embedded graphic has no file");
    assert!(app.run(EDIT_ORIGINAL, json!({})).unwrap_err().contains("embedded"));
    assert!(launched.borrow().is_empty());

    select(&mut app, &[linked]);
    assert!(menu_enabled(&app, EDIT_ORIGINAL));
    let r = app.run(EDIT_ORIGINAL, json!({})).unwrap();
    assert_eq!(r["opened"].as_array().unwrap().len(), 1);
    let calls = launched.borrow().clone();
    assert_eq!(calls.len(), 1);
    assert!(same(&calls[0].0, &file) && calls[0].1.is_none(), "{calls:?}");

    // A missing file can't be opened.
    std::fs::remove_file(&file).unwrap();
    assert!(!menu_enabled(&app, EDIT_ORIGINAL));
    assert!(app.run(EDIT_ORIGINAL, json!({})).unwrap_err().contains("missing"));
    assert_eq!(launched.borrow().len(), 1);
}

#[test]
fn without_a_launcher_the_commands_are_disabled_and_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    // The browser build's host: no launcher.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let (linked, _) = place(&mut app, &file);
    select(&mut app, &[linked]);
    assert!(!menu_enabled(&app, EDIT_ORIGINAL));
    assert!(!menu_enabled(&app, EDIT_WITH));
    assert_eq!(app.run(EDIT_ORIGINAL, json!({})).unwrap_err(), UNAVAILABLE);
    assert_eq!(app.run(EDIT_WITH, json!({"app": "/bin/sh"})).unwrap_err(), UNAVAILABLE);
    assert!(edit_with_items(&app).is_empty());
}

#[test]
fn edit_with_lists_the_hosts_applications_and_opens_the_file_in_the_one_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let painter = application(dir.path());
    let (mut app, launched) = app();
    let (linked, _) = place(&mut app, &file);
    select(&mut app, &[linked]);

    // The submenu's applications, then a separator before Other….
    let items = edit_with_items(&app);
    let labels: Vec<String> = items.iter().filter_map(|i| if let Item::Cmd { label, .. } = i { Some(label.clone()) } else { None }).collect();
    assert_eq!(labels, ["Painter", "Viewer"]);
    assert!(matches!(items.last(), Some(Item::Sep)));
    let listed = app.run(EDIT_WITH, json!({"list": true})).unwrap();
    assert_eq!(listed[1], json!({"name": "Viewer", "path": "/Applications/Viewer.app"}));

    // A chosen application.
    app.run(EDIT_WITH, json!({"app": painter.to_string_lossy()})).unwrap();
    assert_eq!(launched.borrow().last().unwrap().1.as_deref(), Some(painter.as_path()));
    // One that isn't there, and hostile values.
    for bad in [json!({"app": "/no/such/Thing.app"}), json!({"app": ""}), json!({"app": 7}), json!({"asset": "x"})] {
        assert!(app.run(EDIT_WITH, bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(launched.borrow().len(), 1);

    // Other…: the application comes from an open dialog.
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(painter.to_string_lossy().to_string())));
    app.run(EDIT_WITH, json!({"other": true})).unwrap();
    app.settle_dialogs();
    assert_eq!(launched.borrow().len(), 2);
    assert!(same(&launched.borrow()[1].0, &file));
}

/// Edit With › Other… opens the graphics that were selected when it was chosen, not those
/// selected when the dialog is answered.
#[test]
fn other_opens_the_graphics_chosen_before_the_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("first.png"), dir.path().join("second.png"));
    std::fs::write(&first, png(4)).unwrap();
    std::fs::write(&second, png(5)).unwrap();
    let painter = application(dir.path());
    let (mut app, launched) = app();
    let a = app.run("file.place", json!({"path": first.to_string_lossy(), "x": 10, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[]);
    let b = app.run("file.place", json!({"path": second.to_string_lossy(), "x": 200, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[a]);
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(painter.to_string_lossy().to_string())));
    app.run(EDIT_WITH, json!({"other": true})).unwrap();
    select(&mut app, &[b]);
    app.settle_dialogs();
    assert_eq!(launched.borrow().len(), 1);
    assert!(same(&launched.borrow()[0].0, &first), "{:?}", launched.borrow());
}

/// A graphic relinked after Edit Original opened its file isn't updated when that file is saved:
/// the remembered edit is of a file it no longer links to, and updating would read the new one.
#[test]
fn a_relinked_graphic_is_not_updated_from_the_file_edited_before() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("first.png"), dir.path().join("second.png"));
    std::fs::write(&first, png(4)).unwrap();
    std::fs::write(&second, png(5)).unwrap();
    let (mut app, _) = app();
    let (linked, _) = place(&mut app, &first);
    select(&mut app, &[linked]);
    app.run(EDIT_ORIGINAL, json!({})).unwrap();
    let row = |app: &mut DesignApp| app.session.execute("links.list", &json!({})).unwrap()[0].clone();
    let asset = row(&mut app)["asset"].as_u64().unwrap();
    app.run("links.relink", json!({"asset": asset, "path": second.to_string_lossy()})).unwrap();
    // Both files change: the one edited before, and the one now linked.
    std::fs::write(&first, png(9)).unwrap();
    std::fs::write(&second, png(7)).unwrap();
    assert_eq!(refresh_edited(&mut app), 0, "nothing updated");
    assert_eq!(row(&mut app)["pixels"], json!([5, 4]), "the new link's change isn't pulled in");
    assert_eq!(row(&mut app)["status"], "modified", "left to the Links panel");
    // And the edit is forgotten: a later save of the old file changes nothing either.
    std::fs::write(&first, png(11)).unwrap();
    assert_eq!(refresh_edited(&mut app), 0);
}

/// After the other application saves, coming back to the window updates the link.
#[test]
fn an_edited_file_updates_its_link_when_the_window_is_back_in_front() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let (mut app, _) = app();
    let (linked, _) = place(&mut app, &file);
    select(&mut app, &[linked]);
    app.run(EDIT_ORIGINAL, json!({})).unwrap();

    // Nothing changed yet: nothing is updated.
    assert_eq!(refresh_edited(&mut app), 0);
    // The other application saves a wider image: the Links panel shows it modified, and the
    // focus check updates it.
    std::fs::write(&file, png(9)).unwrap();
    let status = |app: &mut DesignApp| app.session.execute("links.list", &json!({})).unwrap()[0]["status"].clone();
    assert_eq!(status(&mut app), "modified");
    assert_eq!(refresh_edited(&mut app), 1);
    assert_eq!(status(&mut app), "ok");
    let pixels = app.session.execute("links.list", &json!({})).unwrap()[0]["pixels"].clone();
    assert_eq!(pixels, json!([9, 4]));
    // Undo puts the old copy back, like Update Link.
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(status(&mut app), "modified");

    // The focus change drives it: losing focus does nothing, regaining it checks again.
    std::fs::write(&file, png(12)).unwrap();
    focus(&mut app, Some(true));
    focus(&mut app, Some(false));
    assert_eq!(status(&mut app), "modified");
    focus(&mut app, Some(true));
    assert_eq!(status(&mut app), "ok");
}

/// Both commands can be reached from the Edit menu (the Edit With one through its submenu), and
/// neither takes a key in a fresh app, so no key press launches another application.
#[test]
fn the_menus_hold_edit_original_and_edit_with_without_a_default_shortcut() {
    fn holds(items: &[Item], command: &str) -> bool {
        items.iter().any(|i| match i {
            Item::Cmd { id, .. } => id == command,
            Item::Sub(_, children) => holds(children, command),
            Item::Sep => false,
        })
    }
    let tree = menus::menu_tree();
    let edit = &tree.iter().find(|(m, _)| *m == "Edit").unwrap().1;
    let (app, _) = app();
    for command in [EDIT_ORIGINAL, EDIT_WITH] {
        assert!(holds(edit, command), "{command} is in the Edit menu");
        assert_eq!(menus::shortcut_of(&app, command), None, "{command} has no key");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_mac_opener_is_open_with_the_application_when_one_is_chosen() {
    let c = launch_command(Path::new("/tmp/a b&c.png"), None).unwrap();
    assert_eq!(c.get_program(), "/usr/bin/open");
    assert_eq!(c.get_args().collect::<Vec<_>>(), ["/tmp/a b&c.png"]);
    let c = launch_command(Path::new("/tmp/x.png"), Some(Path::new("/Applications/Preview.app"))).unwrap();
    assert_eq!(c.get_args().collect::<Vec<_>>(), ["-a", "/Applications/Preview.app", "/tmp/x.png"]);
    // A relative path could read as an option.
    assert!(launch_command(Path::new("-a"), None).is_err());
}

/// `links.editWith` starts only an application: an absolute path to an application bundle on
/// macOS (an `.exe` on Windows, an executable file elsewhere). A program, a script or a document
/// named by a control client, or a relative name, is refused before anything is launched.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn edit_with_starts_only_an_application() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let script = dir.path().join("run.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let fake = dir.path().join("Fake.app");
    std::fs::write(&fake, "not a bundle").unwrap();
    let (mut app, launched) = app();
    let (linked, _) = place(&mut app, &file);
    select(&mut app, &[linked]);
    let mut refused = vec![file.clone(), fake.clone(), PathBuf::from("Painter.app"), PathBuf::from("relative/tool")];
    // An executable script is an application only where executables are (Linux).
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        refused.push(script.clone());
    }
    for bad in &refused {
        let e = app.run(EDIT_WITH, json!({"app": bad.to_string_lossy()})).unwrap_err();
        assert!(e.contains("links.editWith"), "{bad:?}: {e}");
        assert!(check_application(bad).is_err(), "{bad:?}");
    }
    assert!(launched.borrow().is_empty(), "nothing was started");
    #[cfg(target_os = "macos")]
    {
        let bundle = dir.path().join("Painter.APP");
        std::fs::create_dir(&bundle).unwrap();
        assert!(check_application(&bundle).is_ok());
        app.run(EDIT_WITH, json!({"app": bundle.to_string_lossy()})).unwrap();
        assert_eq!(launched.borrow().len(), 1);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    assert!(check_application(&script).is_ok());
}

/// A linked file marked executable isn't handed to the system's opener (`xdg-open` on Linux may
/// run it whatever its name says); one that isn't is.
#[cfg(unix)]
#[test]
fn an_executable_linked_file_is_not_given_to_the_opener() {
    // Only the platforms whose opener may run a file have the check.
    #[cfg(not(target_os = "macos"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photo.png");
        std::fs::write(&file, png(4)).unwrap();
        assert!(check_not_executable(&file, "en").is_ok());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o744)).unwrap();
        assert!(check_not_executable(&file, "en").unwrap_err().contains("executable"));
        assert!(launch_command(&file, None).is_err(), "not opened by the system's opener");
        assert!(launch_command(&file, Some(Path::new("/usr/bin/gimp"))).is_ok(), "an application chosen gets it as an argument");
    }
}

/// Each file is remembered as soon as it opens: when a later one fails to open, the ones opened
/// before it are still updated once they are saved.
#[test]
fn files_opened_before_a_failure_are_still_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("first.png"), dir.path().join("second.png"));
    std::fs::write(&first, png(4)).unwrap();
    std::fs::write(&second, png(5)).unwrap();
    let services = crate::Services {
        launch: Some(Box::new(
            |file: &Path, _: Option<&Path>| {
                if file.file_name().is_some_and(|n| n == "second.png") { Err("no application for it".into()) } else { Ok(()) }
            },
        )),
        ..Default::default()
    };
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({})).unwrap();
    let a = app.run("file.place", json!({"path": first.to_string_lossy(), "x": 10, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[]);
    let b = app.run("file.place", json!({"path": second.to_string_lossy(), "x": 200, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[a, b]);
    let err = app.run(EDIT_ORIGINAL, json!({})).unwrap_err();
    assert!(err.contains("no application for it") && err.contains("first.png"), "the second file didn't open, the first did: {err}");
    std::fs::write(&first, png(9)).unwrap();
    assert_eq!(refresh_edited(&mut app), 1, "the first one was remembered");
}

/// Files edited together and saved before the window is back in front are updated in one undo
/// step.
#[test]
fn edited_files_that_changed_together_update_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("first.png"), dir.path().join("second.png"));
    std::fs::write(&first, png(4)).unwrap();
    std::fs::write(&second, png(5)).unwrap();
    let (mut app, launched) = app();
    let a = app.run("file.place", json!({"path": first.to_string_lossy(), "x": 10, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[]);
    let b = app.run("file.place", json!({"path": second.to_string_lossy(), "x": 200, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[a, b]);
    app.run(EDIT_ORIGINAL, json!({})).unwrap();
    assert_eq!(launched.borrow().len(), 2);
    std::fs::write(&first, png(9)).unwrap();
    std::fs::write(&second, png(10)).unwrap();
    let undo = app.session.doc().unwrap().history.undo.len();
    assert_eq!(refresh_edited(&mut app), 2);
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
}

/// A saved file that can't be read is tried once, not on every look, and doesn't hold back the
/// others; its next save is tried again.
#[test]
fn a_file_that_fails_to_update_waits_for_its_next_change() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("first.png"), dir.path().join("second.png"));
    std::fs::write(&first, png(4)).unwrap();
    std::fs::write(&second, png(5)).unwrap();
    let (mut app, _) = app();
    let a = app.run("file.place", json!({"path": first.to_string_lossy(), "x": 10, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[]);
    let b = app.run("file.place", json!({"path": second.to_string_lossy(), "x": 200, "y": 10})).unwrap()["id"].as_u64().unwrap();
    select(&mut app, &[a, b]);
    app.run(EDIT_ORIGINAL, json!({})).unwrap();

    std::fs::write(&first, b"half-written").unwrap();
    std::fs::write(&second, png(10)).unwrap();
    assert_eq!(refresh_edited(&mut app), 1, "the good file updates");
    let failed = |app: &DesignApp| app.edit_original.edited.iter().filter(|e| e.failed.is_some()).count();
    assert_eq!(failed(&app), 1);
    let undo = app.session.doc().unwrap().history.undo.len();
    assert_eq!(refresh_edited(&mut app), 0, "the bad one is left alone until it changes");
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo);

    std::fs::write(&first, png(12)).unwrap();
    assert_eq!(refresh_edited(&mut app), 1);
    assert_eq!(failed(&app), 0);
}

/// Starting an opener returns at once, and one that soon gives up is heard about afterwards.
#[cfg(unix)]
#[test]
fn an_opener_is_waited_for_off_the_calling_thread() {
    let (tell, told) = std::sync::mpsc::channel();
    let mut slow = std::process::Command::new("/bin/sh");
    slow.args(["-c", "read _ < \"$0\"; exit 3"]);
    // The opener blocks on a pipe until this thread writes to it, so `launch` can't have waited for it.
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    assert!(std::process::Command::new("mkfifo").arg(&gate).status().unwrap().success());
    slow.arg(&gate);
    launch(slow, move |status| tell.send(status.code()).unwrap()).unwrap();
    std::fs::write(&gate, b"go\n").unwrap();
    assert_eq!(told.recv_timeout(std::time::Duration::from_secs(20)).unwrap(), Some(3));
    assert!(launch(std::process::Command::new("/no/such/opener"), |_| {}).is_err(), "one that can't start is an error");
}
