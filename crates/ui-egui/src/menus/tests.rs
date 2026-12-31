use super::context::context_entries;
use super::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

/// The entries (command ids) of a menu bar menu, submenus included.
fn menu_ids(title: &str) -> Vec<&'static str> {
    let items = MENUS.iter().find(|(t, _)| *t == title).map(|(_, items)| *items).unwrap_or_default();
    items.iter().filter_map(|e| e.split_once(':').map(|(_, rest)| rest.split('|').next().unwrap_or(rest))).collect()
}

/// The Object menu's top level in InDesign's order and groups (as InDesign 2023 shows it in
/// Learn Skills Daily's course), with Paths holding Join, Open and Close Path, Convert Shape
/// only shapes, and a Convert Point submenu.
#[test]
fn the_object_menu_is_in_indesigns_order() {
    let items = MENUS.iter().find(|(t, _)| *t == "Object").map(|(_, items)| *items).unwrap();
    // The top-level entries: submenus by name, separators as "-", items by command id.
    let mut top = Vec::new();
    let mut depth = 0;
    for e in items {
        match *e {
            "<" => depth -= 1,
            e if e.starts_with('>') => {
                if depth == 0 {
                    top.push(e.trim_start_matches('>'));
                }
                depth += 1;
            }
            e if depth == 0 => top.push(e.split_once(':').map_or(e, |(_, r)| r.split('|').next().unwrap_or(r))),
            _ => {}
        }
    }
    assert_eq!(
        top,
        [
            "Transform",
            "Transform Again",
            "Arrange",
            "Select",
            "-",
            "object.group",
            "object.ungroup",
            "object.lock",
            "object.unlockAll",
            "object.hide",
            "object.showAll",
            "-",
            "app.objectStylesPanel",
            "-",
            "app.qrCode",
            "-",
            "object.textFrameOptions",
            "object.primaryTextFrame",
            "Anchored Object",
            "-",
            "Fitting",
            "Content",
            "-",
            "Effects",
            "object.cornerOptions",
            "-",
            "app.layerOptions",
            "app.imageColorSettings",
            "app.pdfPage",
            "object.exportOptions",
            "Captions",
            "Clipping Path",
            "-",
            "Flex Layout",
            "-",
            "Paths",
            "Pathfinder",
            "Convert Shape",
            "Convert Point",
        ]
    );
    let ids = menu_ids("Object");
    for id in ["path.join", "path.reverse", "path.convertPoints"] {
        assert!(ids.contains(&id), "{id}");
    }
    let sub = |name: &str| {
        let i = items.iter().position(|e| *e == format!(">{name}")).unwrap();
        items[i + 1..].iter().take_while(|e| **e != "<").copied().collect::<Vec<_>>()
    };
    assert!(sub("Paths").iter().any(|e| e.contains("|Open Path|")) && sub("Paths").iter().any(|e| e.contains("|Close Path|")));
    assert!(!sub("Convert Shape").iter().any(|e| e.contains("openPath") || e.contains("closedPath")), "shapes only");
    assert_eq!(sub("Convert Point").len(), 4);
}

#[test]
fn view_items_are_in_the_view_menu_as_in_indesign() {
    let (view, typ) = (menu_ids("View"), menu_ids("Type"));
    for id in [
        "view.rotateSpread",
        "view.proofSetup",
        "view.proofColors",
        "view.flattenerPreview",
        "view.separations",
        "view.taggedFrames",
        "view.tagMarkers",
        "view.storyEditorStyleColumn",
        "view.storyEditorDepthRuler",
        "view.storyEditorParagraphMarks",
    ] {
        assert!(view.contains(&id), "{id} is in View");
        assert!(!typ.contains(&id), "{id} isn't in Type");
    }
    // Screen Mode and Extras are View submenus; Show Hidden Characters stays in Type.
    assert!(view.contains(&"view.screenMode") && view.contains(&"view.frameEdges"));
    assert!(typ.contains(&"view.hiddenCharacters") && !view.contains(&"view.hiddenCharacters"));
    // W still toggles Normal / Preview without a menu entry.
    assert_eq!(ui_label("view.togglePreview").and_then(|c| c.1), Some("W"));
}

/// Object › Fitting in InDesign's groups: the proportional fits, the frame and content fits,
/// Clear Frame Fitting Options, then the dialog.
#[test]
fn the_fitting_menu_is_grouped_as_indesigns() {
    let items = MENUS.iter().find(|(t, _)| *t == "Object").map(|(_, items)| *items).unwrap();
    let start = items.iter().position(|e| *e == ">Fitting").unwrap() + 1;
    let end = start + items[start..].iter().position(|e| *e == "<").unwrap();
    assert_eq!(
        &items[start..end],
        [
            "ui:fit.fillFrameProportionally",
            "ui:fit.contentProportionally",
            "-",
            "ui:fit.frameToContent",
            "ui:fit.contentToFrame",
            "ui:fit.centerContent",
            "-",
            "cmd:object.clearFittingOptions",
            "-",
            "ui:app.fittingOptions",
        ]
    );
}

/// The submenu paths of a menu bar menu ("View/Screen Mode"), as Edit › Menus keys them.
fn submenu_paths(title: &str) -> Vec<String> {
    let items = MENUS.iter().find(|(t, _)| *t == title).map(|(_, items)| *items).unwrap_or_default();
    let mut stack = vec![title.to_string()];
    let mut out = Vec::new();
    for e in items {
        if let Some(name) = e.strip_prefix('>') {
            let path = format!("{}/{name}", stack.last().map_or("", String::as_str));
            out.push(path.clone());
            stack.push(path);
        } else if *e == "<" {
            stack.pop();
        }
    }
    out
}

/// A command's menu path names the menu entries that really hold it.
#[test]
fn define_lists_command_path_matches_the_type_menu() {
    let spec = designcraft_engine::command_specs().iter().find(|c| c.id == "list.define").expect("list.define is a command");
    assert_eq!(spec.menu[0], "Type");
    assert!(submenu_paths("Type").contains(&spec.menu.join("/")), "{:?} is not a Type submenu", spec.menu);
    assert!(menu_ids("Type").contains(&"list.define"));
}

/// Checks that screen-mode menu checkmarks follow the current Normal or Preview mode.
#[test]
fn screen_mode_shows_the_current_mode() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let mode = |app: &DesignApp, m: &str| checked(app, "view.screenMode", &json!({ "mode": m }));
    assert_eq!((mode(&app, "normal"), mode(&app, "preview")), (Some(true), Some(false)));
    app.ui.screen_mode = crate::ScreenMode::Preview;
    assert_eq!((mode(&app, "normal"), mode(&app, "preview")), (Some(false), Some(true)));
}

/// Checks that translated customization paths match the visible submenu captions, while
/// allowing uncatalogued paths to keep their English fallback.
#[test]
fn hungarian_menu_paths_match_the_visible_submenu_labels() {
    // These paths are displayed by menu customization; they must use the same
    // captions as the actual menu tree, including nested special characters.
    for title in ["Edit", "Type", "View"] {
        for path in submenu_paths(title) {
            let translated = crate::i18n::tr("hu", &path);
            if translated == path {
                continue; // New, uncatalogued paths still fall back to English.
            }
            let visible = path.split('/').map(|part| crate::i18n::tr("hu", part)).collect::<Vec<_>>().join("/");
            assert_eq!(translated, visible, "{path}");
        }
    }
}

fn walk(items: &[Item], out: &mut Vec<(String, String, Value)>) {
    for it in items {
        match it {
            Item::Sub(_, c) => walk(c, out),
            Item::Cmd { label, id, params, .. } => out.push((label.clone(), id.clone(), params.clone())),
            Item::Sep => {}
        }
    }
}

// Exercise the real dropdown, including clipping and wheel input, on a short viewport.
// The menus are the craft framework's: a test finds a title or a row by what the AccessKit tree calls it (a title is a
// `MenuItem` in the `MenuBar`, a row a `MenuItem`, `MenuItemCheckBox` or `MenuItemRadio` in a `Menu`), on a context with
// the framework's runtime, which the menus' layers need.

/// The rect of the shown node of `role` named `name`: kittest also lists hidden nodes (a closing menu keeps its rows
/// under a hidden root while it fades), so a node counts only when neither it nor a node above it is hidden.
fn shown_rect<S>(h: &egui_kittest::Harness<'_, S>, role: Role, name: &str) -> Option<egui::Rect> {
    h.query_all_by_role_and_label(role, name).find_map(|node| {
        let rect = node.rect();
        let mut at = Some(node);
        while let Some(node) = at {
            if node.accesskit_node().is_hidden() {
                return None;
            }
            at = node.parent();
        }
        Some(rect)
    })
}

/// The names of the shown menu rows, in tree order.
fn shown_rows<S>(h: &egui_kittest::Harness<'_, S>) -> Vec<String> {
    let rows = h.query_all_by(|n| matches!(n.role(), Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio));
    let names: Vec<(Role, String)> = rows.filter_map(|n| Some((n.accesskit_node().role(), n.accesskit_node().label()?))).collect();
    names.into_iter().filter(|(role, name)| shown_rect(h, *role, name).is_some()).map(|(_, name)| name).collect()
}

/// A primary click at `pos`, then a few frames.
fn click<S>(h: &mut egui_kittest::Harness<'_, S>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.drag_at(pos);
    h.drop_at(pos);
    h.run_steps(4);
}

/// The menu bar alone in a window of `size`, as the app bar shows it.
fn bar_harness(app: DesignApp, size: egui::Vec2) -> egui_kittest::Harness<'static, DesignApp> {
    // The window's UI fonts, as `DesignApp::ui` installs them before it draws anything: a Mac's shortcut glyphs (⇧) are in them,
    // not in egui's own fonts.
    let ctx = crate::test_window::context();
    crate::theme::install_fonts(&ctx, &app.ui.language);
    let mut h = egui_kittest::HarnessBuilder::<DesignApp>::default().with_context(ctx).with_size(size).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut DesignApp| {
            ui.horizontal(|ui| menu_bar(app, ui));
        },
        app,
    );
    h.run_steps(2);
    h
}

/// A framework menu that stays open near the top left of a window of `size`, showing `runs` as the menu bar and the
/// canvas context menus show them; the row that runs is applied to `app`.
fn open_menu<'a>(app: &'a mut DesignApp, runs: Vec<(&'static str, Vec<Item>)>, size: egui::Vec2) -> egui_kittest::Harness<'a> {
    use craft_ui::contract::overlay::Anchor;
    use craft_ui::contract::{Bind, Props as _, ShowContainer as _, Trigger};
    // The window's UI fonts for the interface language, as `DesignApp::ui` installs them before it draws anything: the
    // rows of a Japanese, Chinese or Korean menu need their faces.
    let ctx = crate::test_window::context();
    crate::theme::install_fonts(&ctx, &app.ui.language);
    let builder = egui_kittest::HarnessBuilder::<()>::default().with_context(ctx);
    let mut h = builder.with_size(size).with_step_dt(1.0 / 60.0).build_ui(move |ui| {
        let opener = ui.allocate_response(egui::vec2(8.0, 8.0), egui::Sense::hover());
        let mut open = true;
        let shown: &DesignApp = app;
        let picked = craft_ui::menu::Menu::new("Test")
            .id(egui::Id::unique("menus-test-menu"))
            .opened_by(&opener, Trigger::Manual)
            .anchor(Anchor::Point(egui::pos2(20.0, 20.0)))
            .open(Bind::bound(&mut open))
            .show(ui, |ui, _| menu_column(shown, ui, &runs))
            .inner
            .flatten();
        if let Some(pick) = picked {
            pick.apply(app);
        }
    });
    h.run_steps(3);
    h
}

#[test]
fn oversized_edit_menu_scrolls_to_preferences() {
    let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let size = egui::vec2(700.0, 260.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut h = bar_harness(app, size);
    let edit = shown_rect(&h, Role::MenuItem, "Edit").expect("the Edit title");
    click(&mut h, edit.center());
    assert!(craft_ui::menu::bar::is_open(&h.ctx), "the Edit menu opened");
    let menu = shown_rect(&h, Role::Menu, "Edit").expect("the open Edit menu");
    // Preferences… is Edit's last row, below the window until the menu scrolls. The framework menu scrolls by the wheel
    // (and the strips at its ends); it has no scroll bar track, which the egui menu's version of this test pressed.
    let in_view = |h: &egui_kittest::Harness<'_, DesignApp>| {
        let menu = shown_rect(h, Role::Menu, "Edit")?;
        // AccessKit clips an off-screen row to an empty rect at the visible edge, which `contains_rect` accepts.
        shown_rect(h, Role::MenuItem, "Preferences…").filter(|row| row.area() > 0.0 && screen.contains_rect(*row) && menu.contains_rect(*row))
    };
    assert!(in_view(&h).is_none(), "Preferences… starts out of view");
    for _ in 0..20 {
        if in_view(&h).is_some() {
            break;
        }
        h.hover_at(menu.left_top() + egui::vec2(40.0, 60.0));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(10);
    }
    assert!(craft_ui::menu::bar::is_open(&h.ctx), "scrolling keeps the menu open");
    let preferences = in_view(&h).expect("Preferences… is visible after scrolling");
    click(&mut h, preferences.center());
    assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("preferences"));
    assert!(!craft_ui::menu::bar::is_open(&h.ctx), "choosing a command dismisses the menu");
}

/// Edit › Menus hides a row; the menu then ends with Show All Menu Items, which shows it again and leaves the menu open.
#[test]
fn hidden_menu_rows_come_back_with_show_all_menu_items() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    run_ui(&mut app, "window.hideMenuItem", &json!({"item": menu_key("Edit", "Cut")})).unwrap().unwrap();
    // Tall enough for the whole Edit menu, so every row is in the window.
    let mut h = bar_harness(app, egui::vec2(900.0, 1600.0));
    let edit = shown_rect(&h, Role::MenuItem, "Edit").expect("the Edit title");
    click(&mut h, edit.center());
    let rows = shown_rows(&h);
    assert!(rows.iter().any(|r| r == "Copy") && !rows.iter().any(|r| r == "Cut"), "Cut is hidden: {rows:?}");
    let show_all = shown_rect(&h, Role::MenuItem, "Show All Menu Items").expect("Show All Menu Items ends the menu");
    click(&mut h, show_all.center());
    assert!(h.state().ui.show_full_menus);
    assert!(craft_ui::menu::bar::is_open(&h.ctx), "the menu stays open");
    let rows = shown_rows(&h);
    assert!(rows.iter().any(|r| r == "Cut"), "Cut is back: {rows:?}");
    assert!(!rows.iter().any(|r| r == "Show All Menu Items"), "{rows:?}");
}

#[test]
fn formatting_affects_text_sends_swatches_to_the_text() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for (name, color) in [("Cyan", "#00ffff"), ("Magenta", "#ff00ff")] {
        let created = app.run("swatch.create", json!({"name": name, "color": color})).unwrap();
        assert_eq!(created["name"], name);
    }
    let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "words", "caret": false})).unwrap();
    let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [fid]})).unwrap();
    let text_fill = |app: &crate::DesignApp| {
        let st = app.session.active().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().clone();
        st.char_format_at(2).over.fill.clone()
    };
    let frame_fill = |app: &crate::DesignApp| app.session.active().unwrap().doc.item(designcraft_doc::ItemId(fid)).unwrap().fill.swatch.clone();
    assert!(!crate::panels::colors_affect_text(&app));
    crate::panels::apply_swatch(&mut app, false, "C=100 M=0 Y=0 K=0", None).unwrap();
    assert_eq!(frame_fill(&app), "C=100 M=0 Y=0 K=0");
    assert_eq!(text_fill(&app), None);
    let r = run_ui(&mut app, "app.formattingAffectsText", &json!({})).unwrap().unwrap();
    assert_eq!(r["on"], true, "toggles on");
    assert!(crate::panels::colors_affect_text(&app));
    crate::panels::apply_swatch(&mut app, false, "C=0 M=100 Y=0 K=0", Some(0.5)).unwrap();
    assert_eq!(frame_fill(&app), "C=100 M=0 Y=0 K=0", "the frame is left alone");
    assert_eq!(text_fill(&app).as_deref(), Some("C=0 M=100 Y=0 K=0"));
    assert_eq!(crate::panels::color_target(&mut app).map(|t| (t.0, t.1)), Some(("C=0 M=100 Y=0 K=0".to_string(), 0.5)));
}

#[test]
fn transform_menu_items_open_their_dialogs() {
    for id in ["transform.move", "transform.scale", "transform.rotate", "transform.shear"] {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        activate(&mut app, id, &Value::Null);
        let dialog = app.ui.dialog.as_ref().map(|d| d.id.clone());
        assert_eq!(dialog.as_deref(), Some(format!("cmd:{id}").as_str()), "{id} opens its dialog");
    }
}

#[test]
fn go_to_row_is_enabled_in_a_table() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": "Notes"})).unwrap();
    app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    assert!(!menu_enabled(&app, "table.goToRow"), "the insertion point is not in a table");
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    assert!(menu_enabled(&app, "table.goToRow"));
}

#[test]
fn pdf_export_menu_item_opens_the_dialog_or_exports() {
    // No params: the menu item opens the options dialog.
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    activate(&mut app, "app.exportPdf", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("pdfExport"));
    // Explicit options: programmatic callers still export directly, opening no dialog.
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    activate(&mut app, "app.exportPdf", &json!({"path": "/tmp/x.pdf"}));
    assert!(app.ui.dialog.is_none());
}

/// With the Type tool in the second frame of a thread, Cmd+B opens Text Frame Options, and OK
/// changes the frame that shows the caret.
#[test]
fn text_frame_options_open_from_the_type_tool() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let text = (0..40).map(|i| format!("Line {i} of the threaded story.")).collect::<Vec<_>>().join(" ");
    let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
    let b = app.run("frame.create", json!({"rect": [36, 200, 300, 700], "content": "text", "text": "", "caret": false})).unwrap();
    let (a, b, sid) = (a["id"].as_u64().unwrap(), b["id"].as_u64().unwrap(), a["story"].as_u64().unwrap());
    app.run("text.thread", json!({"from": a, "to": b})).unwrap();
    // The end of the story is in the second frame.
    app.run("text.select", json!({"story": sid, "anchor": text.len()})).unwrap();
    assert!(super::state::enabled(&app, "object.textFrameOptions"), "the menu item is enabled while typing");
    let ctx = egui::Context::default();
    press_keys(&mut app, &ctx, &[(egui::Key::B, egui::Modifiers::COMMAND)]);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("textFrameOptions"), "Cmd+B opens the dialog while typing");
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("columns".into(), json!(3));
    }
    crate::dialogs::confirm(&mut app).unwrap();
    let columns = |app: &crate::DesignApp, id: u64| {
        app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).and_then(|i| i.text_frame().map(|t| t.options.columns))
    };
    assert_eq!((columns(&app, a), columns(&app, b)), (Some(1), Some(3)));
}

#[test]
fn snap_preferences_are_a_command() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let r = run_ui(&mut app, "view.snapPreferences", &json!({"smartSpacing": false, "zone": 8})).unwrap().unwrap();
    assert_eq!(r["smartSpacing"], false);
    assert_eq!(r["alignEdges"], true, "unnamed switches keep their value");
    assert_eq!(r["zone"], 8.0);
    assert!(!app.ui.smart_spacing && (app.ui.snap_zone - 8.0).abs() < 1e-9);
    let r = run_ui(&mut app, "view.snapPreferences", &json!({"zone": -3})).unwrap().unwrap();
    assert_eq!(r["zone"], 0.0, "a negative zone turns snapping off");
}

/// Every command with a shortcut in effect: (command key, shortcut), in dispatch order. UI
/// commands come first: where one shares keys with an engine command (⌘N, ⌘O…) it's the one
/// with the dialog.
fn effective_shortcuts(app: &DesignApp) -> Vec<(String, String)> {
    app.keymap.catalog().iter().filter_map(|b| crate::keys::shortcut(&app.keymap, &b.command).map(|s| (b.command.key(), s))).collect()
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn shortcut_edits_wait_for_the_dialog_and_the_menu_bar_owns_its_paste_chord() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    crate::shortcuts_dialog::open(&mut app, None);
    for (id, p) in [
        ("window.setShortcut", json!({"id": "app.palette", "shortcut": "F2"})),
        ("window.resetShortcuts", json!({})),
        ("window.importShortcuts", json!({"text": ""})),
    ] {
        assert!(run_ui(&mut app, id, &p).unwrap().is_err(), "{id} while the dialog is open");
    }
    crate::shortcuts_dialog::close(&mut app, false).unwrap();
    // A chord of the user's: the default one is the bar's from the start.
    run_ui(&mut app, "window.setShortcut", &json!({"id": "edit.pasteInPlace", "shortcut": "Cmd+Alt+V", "steal": true})).unwrap().unwrap();
    let held = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
    app.native_menu = true;
    assert_eq!(paste_chord_command(&app, held), Some("edit.pasteInPlace"), "before the bar carries it");
    app.native_shortcuts.insert("edit.pasteInPlace".into(), "Cmd+Alt+V".into());
    assert_eq!(paste_chord_command(&app, held), None, "the bar's key equivalent runs it, once");
}

#[test]
fn custom_shortcuts_override_defaults() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert_eq!(shortcut_of(&app, "app.preferences").as_deref(), Some("Cmd+K"));
    let r = run_ui(&mut app, "window.setShortcut", &json!({"id": "app.preferences", "shortcut": "Cmd+Alt+Shift+9"})).unwrap().unwrap();
    assert_eq!(r["shortcut"], "Cmd+Alt+Shift+9");
    assert!(effective_shortcuts(&app).contains(&("app.preferences".into(), "Cmd+Alt+Shift+9".into())));
    // Taking another command's keys reports the conflict.
    let r = run_ui(&mut app, "window.setShortcut", &json!({"id": "app.palette", "shortcut": "Cmd+Alt+Shift+9"})).unwrap().unwrap();
    assert_eq!(r["conflicts"], json!(["app.preferences"]));
    run_ui(&mut app, "window.setShortcut", &json!({"id": "app.palette", "shortcut": ""})).unwrap().unwrap();
    assert_eq!(shortcut_of(&app, "app.palette"), None);
    assert!(run_ui(&mut app, "window.setShortcut", &json!({"id": "app.palette", "shortcut": "Cmd+Nope"})).unwrap().is_err());
    run_ui(&mut app, "window.resetShortcuts", &json!({})).unwrap().unwrap();
    // ⌘N is the New Document dialog, not a bare file.new.
    let first_cmd_n = effective_shortcuts(&app).into_iter().find(|(_, s)| s == "Cmd+N").map(|(i, _)| i);
    assert_eq!(first_cmd_n.as_deref(), Some("app.newDocumentDialog"));
    assert_eq!(shortcut_of(&app, "app.palette").as_deref(), Some("Cmd+Enter"));
    assert_eq!(
        crate::keys::chord_text(egui::Modifiers { command: true, shift: true, ..Default::default() }, egui::Key::K).as_deref(),
        Some("Cmd+Shift+K")
    );
    if cfg!(target_os = "macos") {
        assert_eq!(shortcut_text("Cmd+Alt+3"), "⌥⌘3");
        assert_eq!(shortcut_text("Cmd+Shift+."), "⇧⌘.");
    } else {
        assert_eq!(shortcut_text("Cmd+Alt+3"), "Ctrl+Alt+3");
    }
}

/// One frame of key presses through the shortcut dispatcher.
fn press_keys(app: &mut crate::DesignApp, ctx: &egui::Context, keys: &[(egui::Key, egui::Modifiers)]) {
    let events = keys
        .iter()
        .flat_map(|&(key, modifiers)| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }))
        .collect();
    ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| shortcuts(app, &ui.ctx().clone())).textures_delta.clear();
}

#[test]
fn shortcuts_saved_as_a_map_by_older_versions_load_unchanged() {
    let saved = br#"{"shortcuts": {"app.preferences": "Cmd+Alt+Shift+9", "app.palette": "", "file.close": [""]}}"#;
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui = crate::UiState::from_preferences_json(saved).unwrap();
    app.sync_keymap();
    assert_eq!(shortcut_of(&app, "app.preferences").as_deref(), Some("Cmd+Alt+Shift+9"));
    assert_eq!(shortcut_of(&app, "app.palette"), None, "a removed default stays removed");
    assert_eq!(shortcut_of(&app, "file.close"), None);
    assert_eq!(shortcut_of(&app, "app.save").as_deref(), Some("Cmd+S"));
    // Saved again it reads back the same, in the map form an older version reads.
    let resaved = serde_json::to_vec(&app.ui).unwrap();
    assert_eq!(crate::UiState::from_preferences_json(&resaved).unwrap().shortcuts, app.ui.shortcuts);
    let saved: Value = serde_json::from_slice(&resaved).unwrap();
    assert_eq!(saved["shortcuts"], json!({"app.preferences": "Cmd+Alt+Shift+9", "app.palette": "", "file.close": ""}));
}

#[test]
fn panel_shortcuts_open_their_panels() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = egui::Context::default();
    let shown = |app: &crate::DesignApp, p: &str| crate::panel_docking::showing(app, p);
    app.run("window.panel.close", json!({"panel": "layers"})).unwrap();
    assert!(!shown(&app, "layers"));
    press_keys(&mut app, &ctx, &[(egui::Key::F7, egui::Modifiers::NONE)]);
    assert!(shown(&app, "layers"), "F7 opens Layers");
    // A panel without a default key takes one.
    let r = run_ui(&mut app, "window.setShortcut", &json!({"id": "window.panel", "params": {"panel": "links"}, "shortcut": "Shift+F12"}))
        .unwrap()
        .unwrap();
    assert_eq!(r["shortcut"], "Shift+F12");
    press_keys(&mut app, &ctx, &[(egui::Key::F12, egui::Modifiers::SHIFT)]);
    assert!(shown(&app, "links"), "the new key opens Links");
}

/// Panels and tools were each one command id with the panel or tool in its params; the keymap now has a command id for each.
/// A ui.json, a stored shortcut set and an exported set that name them the old way load with the same bindings, and the keys run
/// the same panels and tools.
#[test]
fn shortcuts_saved_under_the_old_panel_and_tool_keys_load_with_the_same_bindings() {
    let pen = r#"tool.select {"tool":"pen"}"#;
    let layers = r#"window.panel {"panel":"layers"}"#;
    let saved = json!({
        "shortcuts": {(pen): "Y", (layers): "Shift+F3", "app.palette": "Cmd+Alt+Shift+9"},
        "shortcutsMore": {(pen): ["F9"]},
        "shortcutSets": {"version": 1, "active": "Mine", "sets": [{"name": "Mine", "overrides": [
            {"command": pen, "keys": ["Y", "F9"]},
            {"command": layers, "keys": ["Shift+F3"]},
            {"command": "app.palette", "keys": ["Cmd+Alt+Shift+9"]},
        ]}]},
    });
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.ui = crate::UiState::from_preferences_json(&serde_json::to_vec(&saved).unwrap()).unwrap();
    app.sync_keymap();
    let texts = |app: &crate::DesignApp, command: &craft_keymap::CommandRef| -> Vec<String> {
        app.keymap.bindings(command).iter().map(|b| b.trigger.to_string()).collect()
    };
    assert_eq!(texts(&app, &crate::keys::tool("pen")), ["Y", "F9"]);
    assert_eq!(texts(&app, &crate::keys::panel("layers")), ["Shift+F3"]);
    assert_eq!(shortcut_of(&app, "app.palette").as_deref(), Some("Cmd+Alt+Shift+9"));
    assert!(app.keymap.problems().is_empty(), "no saved key is left naming a command that is not there: {:?}", app.keymap.problems());
    assert_eq!(app.ui.shortcut_sets.active(), "Mine");
    assert_eq!(app.ui.shortcut_sets.active_overrides(&crate::shortcuts_dialog::BUILTINS), &app.ui.shortcuts, "the stored set migrated too");
    assert!(app.ui.shortcuts.get(pen).is_none() && app.ui.shortcuts.get(layers).is_none(), "the old keys are gone");
    // The same keys run the same tool and panel.
    let ctx = egui::Context::default();
    press_keys(&mut app, &ctx, &[(egui::Key::F9, egui::Modifiers::NONE)]);
    assert_eq!(app.session.tool_id(), "pen", "F9 selects the Pen");
    press_keys(&mut app, &ctx, &[(egui::Key::F3, egui::Modifiers::SHIFT)]);
    assert!(crate::panel_docking::showing(&app, "layers"), "Shift+F3 opens Layers");
    // An exported set that names them the old way.
    let mut exported = json!({"format": "craft-keymap", "version": 1, "name": "Old", "overrides": [{"command": pen, "keys": ["Y"]}]});
    crate::keys::migrate_sets_value(&mut exported);
    assert_eq!(exported["overrides"], json!([{"command": crate::keys::tool("pen").key(), "keys": ["Y"]}]));
    // The control channel still names them with params, and by the new key.
    for (id, params) in [("tool.select", json!({"tool": "pen"})), ("tool.select.pen", Value::Null)] {
        let r = run_ui(&mut app, "window.setShortcut", &json!({"id": id, "params": params, "shortcut": "Shift+F4"})).unwrap().unwrap();
        assert_eq!(r["shortcut"], "Shift+F4", "{id}");
    }
}

#[test]
fn a_reassigned_tool_key_selects_the_tool_and_the_old_key_does_not() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = egui::Context::default();
    let none = egui::Modifiers::NONE;
    run_ui(&mut app, "window.setShortcut", &json!({"id": "pen", "shortcut": "Y"})).unwrap().unwrap();
    press_keys(&mut app, &ctx, &[(egui::Key::P, none)]);
    assert_eq!(app.session.tool_id(), "selection", "P no longer selects the Pen");
    press_keys(&mut app, &ctx, &[(egui::Key::Y, none)]);
    assert_eq!(app.session.tool_id(), "pen");
    // Tools sharing a key take turns.
    press_keys(&mut app, &ctx, &[(egui::Key::B, none)]);
    assert_eq!(app.session.tool_id(), "contentCollector");
    press_keys(&mut app, &ctx, &[(egui::Key::B, none)]);
    assert_eq!(app.session.tool_id(), "contentPlacer");
}

#[test]
fn split_window_panes_have_their_own_views() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app);
    assert_eq!(run_ui(&mut app, "window.split", &json!({})).unwrap().unwrap(), json!(true));
    frame(&mut app);
    frame(&mut app);
    // Both panes have a canvas, each half as wide.
    let r0 = app.canvas_rect.unwrap();
    let r1 = app.other_pane.as_ref().and_then(|o| o.1).unwrap();
    assert!(r0.width() < 800.0 && r1.width() < 800.0 && (r0.center().x - r1.center().x).abs() > 300.0, "{r0:?} {r1:?}");
    // Zooming the right pane leaves the left alone.
    app.switch_pane(1);
    let z0 = app.view().unwrap().zoom;
    crate::canvas::set_zoom(&mut app, z0 * 3.0);
    app.switch_pane(0);
    assert!((app.view().unwrap().zoom - z0).abs() < 1e-9);
    app.switch_pane(1);
    assert!((app.view().unwrap().zoom - z0 * 3.0).abs() < 1e-6);
    assert_eq!(run_ui(&mut app, "window.split", &json!({})).unwrap().unwrap(), json!(false));
    assert_eq!(app.pane, 0);
    frame(&mut app);
}

#[test]
fn split_window_dispatches_text_once_to_the_shared_document() {
    for focus_pane in [0, 1] {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let made = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
        let story = made["story"].as_u64().unwrap();
        app.session.set_tool("type");
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        assert!(app.session.wants_text());
        app.run("window.split", json!({"on": true})).unwrap();
        app.focus_pane = focus_pane;

        let ctx = crate::test_window::context();
        let frame = |app: &mut crate::DesignApp, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            });
            out.textures_delta.clear();
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        let undo_before = app.session.active().unwrap().history.undo.len();
        frame(&mut app, vec![egui::Event::Text("A".into())]);
        let text = app.run("story.get", json!({"story": story})).unwrap();
        assert_eq!(text["text"], "A", "one key press with pane {focus_pane} focused");
        assert_eq!(app.session.active().unwrap().history.undo.len(), undo_before + 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.run("story.get", json!({"story": story})).unwrap()["text"], "");

        // A press and key arriving together must use the newly focused pane, whichever
        // canvas is drawn first. Middle-click changes pane focus without moving the caret.
        let other = app.other_pane.as_ref().and_then(|p| p.1).unwrap().center();
        frame(&mut app, vec![egui::Event::PointerMoved(other)]);
        frame(
            &mut app,
            vec![
                egui::Event::PointerButton { pos: other, button: egui::PointerButton::Middle, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::Text("B".into()),
            ],
        );
        assert_eq!(app.focus_pane, 1 - focus_pane);
        // The craft UI runtime lets a frame carry at most one pointer press as its last pointer event: what arrives after
        // it waits and leads the next frame (`hold_back_presses`). The text is dispatched in that frame, by the pane the
        // press focused, once.
        frame(&mut app, vec![]);
        assert_eq!(app.run("story.get", json!({"story": story})).unwrap()["text"], "B", "a key in the pane-switch frame is dispatched once");
        assert_eq!(app.session.active().unwrap().history.undo.len(), undo_before + 1);
    }
}

#[test]
fn split_window_click_focus_routes_menu_zoom_but_hover_scroll_stays_local() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("window.split", json!({"on": true})).unwrap();
    let ctx = crate::test_window::context();
    let mut time = 0.0;
    let mut frame = |app: &mut crate::DesignApp, events| {
        time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let left = app.canvas_rect.unwrap().center();
    let right = app.other_pane.as_ref().and_then(|p| p.1).unwrap().center();
    let cameras = |app: &mut crate::DesignApp| {
        let current = app.pane;
        app.switch_pane(0);
        let left = *app.view().unwrap();
        app.switch_pane(1);
        let right = *app.view().unwrap();
        app.switch_pane(current);
        [left, right]
    };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    frame(&mut app, vec![egui::Event::PointerMoved(right)]);
    frame(&mut app, vec![button(right, true)]);
    frame(&mut app, vec![button(right, false)]);
    assert_eq!((app.pane, app.focus_pane), (1, 1));
    let before = cameras(&mut app);
    app.run("view.zoom", json!({"zoom": 2.0})).unwrap();
    let zoomed = cameras(&mut app);
    assert_eq!(zoomed[0], before[0], "menu zoom leaves the other camera alone");
    assert!((zoomed[1].zoom - 2.0).abs() < 1e-9);

    frame(&mut app, vec![egui::Event::PointerMoved(left)]);
    frame(
        &mut app,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -40.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        }],
    );
    let scrolled = cameras(&mut app);
    assert_eq!(scrolled[1], zoomed[1], "hover scroll leaves the focused camera alone");
    assert_ne!(scrolled[0].origin, zoomed[0].origin);
    assert_eq!((app.pane, app.focus_pane), (1, 1), "hovering does not move menu focus");

    frame(&mut app, vec![button(left, true)]);
    frame(&mut app, vec![button(left, false)]);
    assert_eq!((app.pane, app.focus_pane), (0, 0));
    app.run("view.zoom", json!({"zoom": 1.0})).unwrap();
    let final_views = cameras(&mut app);
    assert!((final_views[0].zoom - 1.0).abs() < 1e-9);
    assert_eq!(final_views[1], scrolled[1]);
}

#[test]
fn split_window_contextual_bars_have_independent_widget_ids() {
    fn id_warnings(shape: &egui::Shape, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| id_warnings(shape, found)),
            egui::Shape::Text(text) if text.galley.text().contains("use of widget ID") => found.push(text.galley.text().to_string()),
            _ => {}
        }
    }

    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for rect in [[36, 36, 280, 180], [300, 36, 550, 180]] {
        app.run("frame.create", json!({"rect": rect, "content": "unassigned"})).unwrap();
    }
    app.run("edit.selectAll", json!({})).unwrap();
    app.run("window.split", json!({"on": true})).unwrap();
    let ctx = crate::test_window::context();
    ctx.options_mut(|options| options.warn_on_id_clash = true);
    let mut warnings = Vec::new();
    for _ in 0..4 {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        warnings.clear();
        for shape in &output.shapes {
            id_warnings(&shape.shape, &mut warnings);
        }
        output.textures_delta.clear();
    }
    assert!(warnings.is_empty(), "both bars reused the same interactive widget IDs: {warnings:?}");
    let bars: Vec<_> =
        (0_u8..2).map(|pane| ctx.memory(|memory| memory.area_rect(egui::Id::unique(("task_bar", egui::ViewportId::ROOT, pane)))).unwrap()).collect();
    assert!(!bars[0].intersects(bars[1]), "each pane keeps its own bar: {bars:?}");
}

/// Checks the document-grid menu label, shortcut, checkmark and repeated toggle behavior.
#[test]
fn show_document_grid_toggles_from_the_grids_and_guides_menu() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let tree = menu_tree();
    let mut items = vec![];
    for (_, entries) in &tree {
        walk(entries, &mut items);
    }
    assert!(items.iter().any(|(label, id, _)| id == "view.documentGrid" && label == "Show/Hide Document Grid"));
    assert_eq!(shortcut_of(&app, "view.documentGrid").as_deref(), Some("Cmd+'"));
    assert_eq!(checked(&app, "view.documentGrid", &json!({})), Some(false));
    assert_eq!(run_ui(&mut app, "view.documentGrid", &json!({})).unwrap().unwrap(), json!(true));
    assert!(app.ui.document_grid);
    assert_eq!(checked(&app, "view.documentGrid", &json!({})), Some(true));
    run_ui(&mut app, "view.documentGrid", &json!({})).unwrap().unwrap();
    assert!(!app.ui.document_grid);
}

/// Checks language selection and rejection of unknown language codes, Preferences dispatch,
/// a translated menu label and preservation of document data when switching to Arabic.
#[test]
fn interface_language_switches_and_validates() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    run_ui(&mut app, "app.language", &json!({"lang": "de"})).unwrap().unwrap();
    assert_eq!(app.ui.language, "de");
    assert_eq!(checked(&app, "app.language", &json!({"lang": "de"})), Some(true));
    assert!(run_ui(&mut app, "app.language", &json!({"lang": "xx"})).unwrap().is_err());
    assert_eq!(app.ui.language, "de");
    // The language is set in Preferences, not from a menu; without `lang` the command opens it.
    let mut items = Vec::new();
    for (_, entries) in menu_tree() {
        walk(&entries, &mut items);
    }
    assert!(!items.iter().any(|(_, id, _)| id == "app.language"), "no menu item sets the language");
    run_ui(&mut app, "app.language", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("preferences"));
    assert_eq!(app.ui.language, "de");
    app.ui.dialog = None;

    run_ui(&mut app, "app.language", &json!({"lang": "zh"})).unwrap().unwrap();
    assert_eq!(app.ui.language, "zh");
    assert_ne!(crate::i18n::tr(&app.ui.language, "File"), "File");

    app.run("file.new", json!({"pages": 4, "facingPages": true})).unwrap();
    let before = serde_json::to_value(&app.session.doc().unwrap().doc).unwrap();
    run_ui(&mut app, "app.language", &json!({"lang": "ar"})).unwrap().unwrap();
    assert_eq!(app.ui.language, "ar");
    assert_eq!(checked(&app, "app.language", &json!({"lang": "ar"})), Some(true));
    assert_eq!(before, serde_json::to_value(&app.session.doc().unwrap().doc).unwrap());

    run_ui(&mut app, "app.language", &json!({"lang": "pt-br"})).unwrap().unwrap();
    assert_eq!(app.ui.language, "pt-br");
    assert_eq!(checked(&app, "app.language", &json!({"lang": "pt-br"})), Some(true));

    run_ui(&mut app, "app.language", &json!({"lang": "it"})).unwrap().unwrap();
    assert_eq!(app.ui.language, "it");
    assert_eq!(checked(&app, "app.language", &json!({"lang": "it"})), Some(true));
}

/// Checks Hungarian selection, a translated menu label and saved UI preferences without changing
/// document data or translating user-defined names.
#[test]
fn hungarian_language_is_selectable_persisted_and_keeps_document_data() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4, "facingPages": true})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 200, 200], "content": "text", "text": "My words · Árvíztűrő tükörfúrógép"})).unwrap();
    let before = serde_json::to_value(&app.session.doc().unwrap().doc).unwrap();
    run_ui(&mut app, "app.language", &json!({"lang": "hu"})).unwrap().unwrap();
    assert_eq!(checked(&app, "app.language", &json!({"lang": "hu"})), Some(true));
    assert_eq!(before, serde_json::to_value(&app.session.doc().unwrap().doc).unwrap());
    let bytes = serde_json::to_vec(&app.ui).unwrap();
    let restored: crate::UiState = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.language, "hu");
    assert_ne!(crate::i18n::tr(&restored.language, "File"), "File");
    assert_eq!(crate::i18n::tr(&restored.language, "A custom name"), "A custom name");
    assert!(crate::i18n::LANGUAGES.contains(&("hu", "Magyar")), "Preferences lists Hungarian by its own name");
}

/// Checks Ukrainian selection, a translated menu label and saved UI preferences without changing
/// document data or translating user-defined names.
#[test]
fn ukrainian_language_is_selectable_persisted_and_keeps_document_data() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4, "facingPages": true})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 200, 200], "content": "text", "text": "My words · Мої слова"})).unwrap();
    let before = serde_json::to_value(&app.session.doc().unwrap().doc).unwrap();
    run_ui(&mut app, "app.language", &json!({"lang": "uk"})).unwrap().unwrap();
    assert_eq!(checked(&app, "app.language", &json!({"lang": "uk"})), Some(true));
    assert_eq!(before, serde_json::to_value(&app.session.doc().unwrap().doc).unwrap());
    let bytes = serde_json::to_vec(&app.ui).unwrap();
    let restored: crate::UiState = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.language, "uk");
    assert_ne!(crate::i18n::tr(&restored.language, "File"), "File");
    assert_eq!(crate::i18n::tr(&restored.language, "A custom name"), "A custom name");
    assert!(crate::i18n::LANGUAGES.contains(&("uk", "Українська")), "Preferences lists Ukrainian by its own name");
}

/// Checks Russian selection, a translated menu label and saved UI preferences without changing
/// document data or translating user-defined names.
#[test]
fn russian_language_is_selectable_persisted_and_keeps_document_data() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4, "facingPages": true})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 200, 200], "content": "text", "text": "My words · Мои слова"})).unwrap();
    let before = serde_json::to_value(&app.session.doc().unwrap().doc).unwrap();
    run_ui(&mut app, "app.language", &json!({"lang": "ru"})).unwrap().unwrap();
    assert_eq!(checked(&app, "app.language", &json!({"lang": "ru"})), Some(true));
    assert_eq!(before, serde_json::to_value(&app.session.doc().unwrap().doc).unwrap());
    let bytes = serde_json::to_vec(&app.ui).unwrap();
    let restored: crate::UiState = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.language, "ru");
    assert_ne!(crate::i18n::tr(&restored.language, "File"), "File");
    assert_eq!(crate::i18n::tr(&restored.language, "A custom name"), "A custom name");
    assert!(crate::i18n::LANGUAGES.contains(&("ru", "Русский")), "Preferences lists Russian by its own name");
}

#[test]
fn every_interface_language_is_selectable_persisted_and_keeps_document_data() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4, "facingPages": true})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 200, 200], "content": "text", "text": "My words · Мої слова · Zażółć gęślą jaźń"})).unwrap();
    let before = serde_json::to_value(&app.session.doc().unwrap().doc).unwrap();
    for (code, _) in crate::i18n::LANGUAGES {
        run_ui(&mut app, "app.language", &json!({"lang": code})).unwrap().unwrap();
        assert_eq!(app.ui.language, *code);
        assert_eq!(checked(&app, "app.language", &json!({"lang": code})), Some(true), "{code}");
        assert_eq!(before, serde_json::to_value(&app.session.doc().unwrap().doc).unwrap(), "{code}");
        let bytes = serde_json::to_vec(&app.ui).unwrap();
        let restored: crate::UiState = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.language, *code);
    }
}

/// Checks that `app.language` gates Turkish (`tr`) on the same catalog-availability check as the
/// Preferences picker and native menu: rejecting `tr` without altering the stored language when
/// absent, and accepting and translating when embedded.
#[test]
fn turkish_app_language_gates_on_embedded_catalog() {
    const SHARED_TSV: &str = "\tFile\tDosya\n";
    const APP_TSV: &str = "count\tNumber:\tSayı:\n";
    static EMBEDDED: &[(&str, &str, &str)] = &[("tr", SHARED_TSV, APP_TSV)];
    static CATALOG: std::sync::OnceLock<crate::i18n::SharedCatalog> = std::sync::OnceLock::new();

    crate::i18n::with_test_turkish_catalog(None, || {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        run_ui(&mut app, "app.language", &json!({"lang": "de"})).unwrap().unwrap();
        assert_eq!(app.ui.language, "de");
        assert!(!crate::i18n::picker_languages().iter().any(|(c, _)| *c == "tr"));
        assert!(!crate::i18n::is_supported_language("tr"));
        assert!(run_ui(&mut app, "app.language", &json!({"lang": "tr"})).unwrap().is_err());
        assert_eq!(app.ui.language, "de");
        assert_eq!(checked(&app, "app.language", &json!({"lang": "de"})), Some(true));
        assert_eq!(checked(&app, "app.language", &json!({"lang": "tr"})), Some(false));
    });

    let catalog = CATALOG.get_or_init(|| crate::i18n::SharedCatalog::new(EMBEDDED, "tr"));
    crate::i18n::with_test_turkish_catalog(Some(catalog), || {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert!(crate::i18n::picker_languages().iter().any(|(c, _)| *c == "tr"));
        assert!(crate::i18n::is_supported_language("tr"));
        assert_eq!(run_ui(&mut app, "app.language", &json!({"lang": "tr"})).unwrap().unwrap(), json!("tr"));
        assert_eq!(app.ui.language, "tr");
        assert_eq!(checked(&app, "app.language", &json!({"lang": "tr"})), Some(true));
        assert_eq!(crate::i18n::tr(&app.ui.language, "File"), "Dosya");
        assert_eq!(crate::i18n::tr_context(&app.ui.language, "Number:", "count"), "Sayı:");
    });
}

#[test]
fn arabic_dialog_and_language_switch_keep_finite_widget_geometry() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp| {
        for _ in 0..4 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                    max_texture_side: Some(8192),
                    ..Default::default()
                },
                |ui| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
            );
            output.textures_delta.clear();
        }
    };
    app.run("app.language", json!({"lang": "ar"})).unwrap();
    frame(&mut app);
    app.run("app.newDocumentDialog", json!({})).unwrap();
    frame(&mut app); // egui asserts that all allocated rectangles are finite.
    crate::dialogs::confirm(&mut app).unwrap();
    frame(&mut app);
    assert_eq!(app.session.documents().len(), 1);
    for lang in ["uk", "ru", "zh", "", "ar", "pt-br", "it", "cs", "pl", "ka"] {
        app.run("app.language", json!({"lang": lang})).unwrap();
        frame(&mut app);
    }
}

#[test]
fn story_direction_is_checked() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [72, 72, 200, 400], "content": "text", "text": "縦", "vertical": true})).unwrap();
    assert_eq!(checked(&app, "type.storyDirection", &json!({"vertical": true})), Some(true));
    assert_eq!(checked(&app, "type.storyDirection", &json!({"vertical": false})), Some(false));
}

#[test]
fn proof_setup_and_colors() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert_eq!(checked(&app, "view.proofColors", &Value::Null), Some(false));
    let r = run_ui(&mut app, "view.proofSetup", &json!({"target": "deuteranopia"})).unwrap().unwrap();
    assert_eq!(r["on"], true);
    assert_eq!(checked(&app, "view.proofSetup", &json!({"target": "deuteranopia"})), Some(true));
    run_ui(&mut app, "view.proofSetup", &json!({"simulatePaper": "toggle"})).unwrap().unwrap();
    assert!(app.ui.proof_setup.simulate_paper);
    run_ui(&mut app, "view.proofColors", &json!({})).unwrap().unwrap();
    assert!(!app.ui.proof_colors);
    assert!(run_ui(&mut app, "view.proofSetup", &json!({"target": "nope"})).unwrap().is_err());
}

#[test]
fn lock_guides_and_lock_column_guides_are_checked_in_grids_and_guides() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let view = menu_ids("View");
    assert!(view.contains(&"view.lockGuides") && view.contains(&"view.lockColumnGuides"));
    assert_eq!(ui_label("view.lockGuides").and_then(|c| c.1), Some("Cmd+Alt+;"));
    // Lock Guides: off at first, toggles, and `on` sets it.
    assert_eq!(checked(&app, "view.lockGuides", &Value::Null), Some(false));
    assert_eq!(app.run("view.lockGuides", json!({})).unwrap(), json!(true));
    assert!(app.ui.guides_locked);
    assert_eq!(app.run("view.lockGuides", json!({"on": true})).unwrap(), json!(true));
    assert_eq!(checked(&app, "view.lockGuides", &Value::Null), Some(true));
    assert_eq!(app.run("view.lockGuides", json!({"on": false})).unwrap(), json!(false));
    // Lock Column Guides: the document's setting, on in new documents.
    assert_eq!(checked(&app, "view.lockColumnGuides", &Value::Null), Some(true));
    app.run("view.lockColumnGuides", json!({})).unwrap();
    assert_eq!(checked(&app, "view.lockColumnGuides", &Value::Null), Some(false));
}

#[test]
fn fitting_has_indesigns_shortcuts() {
    // LYH Studio episode 6 (7:00): "Fit Content to Frame (Ctrl + Shift + Alt + C)" fills the
    // photo frames proportionally.
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let f = app.run("frame.create", json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
    app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
    app.run("selection.set", json!({"ids": [f]})).unwrap();
    let width = |app: &crate::DesignApp| {
        let it = app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().clone();
        let designcraft_doc::Content::Graphic(g) = &it.content else { panic!("graphic") };
        it.xf.transform_rect_bbox(g.xf.transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1))).width()
    };
    for (id, keys) in [
        ("fit.fillFrameProportionally", "Cmd+Alt+Shift+C"),
        ("fit.contentProportionally", "Cmd+Alt+Shift+E"),
        ("fit.frameToContent", "Cmd+Alt+C"),
        ("fit.contentToFrame", "Cmd+Alt+E"),
        ("fit.centerContent", "Cmd+Shift+E"),
    ] {
        assert_eq!(shortcut_of(&app, id).as_deref(), Some(keys));
    }
    let ctx = egui::Context::default();
    let press = |app: &mut crate::DesignApp, key: egui::Key| {
        let modifiers =
            egui::Modifiers { alt: true, ctrl: !cfg!(target_os = "macos"), shift: true, mac_cmd: cfg!(target_os = "macos"), command: true };
        let input = egui::RawInput {
            events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| shortcuts(app, &ui.ctx().clone()));
        out.textures_delta.clear();
    };
    press(&mut app, egui::Key::C);
    assert!((width(&app) - 400.0).abs() < 1e-6, "filled: {}", width(&app));
    press(&mut app, egui::Key::E);
    assert!((width(&app) - 200.0).abs() < 1e-6, "fitted: {}", width(&app));
}

/// Frame Fitting Options shows and reads its crop amounts in the document's ruler unit (#2812).
#[test]
fn fitting_options_follow_the_ruler_units() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "millimeters"})).unwrap();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let f = app.run("frame.create", json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
    app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
    app.run("selection.set", json!({"ids": [f]})).unwrap();
    run_ui(&mut app, "app.fittingOptions", &json!({})).unwrap().unwrap();
    let d = app.ui.dialog.as_ref().expect("Frame Fitting Options dialog");
    assert_eq!(d.id, "fittingOptions");
    assert_eq!(d.unit, designcraft_geom::Unit::Millimeters, "a bare number means the ruler unit");
    for k in ["cropTop", "cropLeft", "cropBottom", "cropRight"] {
        assert!(d.s(k).contains("mm"), "{k} is prefilled in millimetres, got {:?}", d.s(k));
    }
    // A bare number typed in a crop field is millimetres, not points.
    app.ui.dialog.as_mut().unwrap().fields.insert("cropTop".into(), json!("2"));
    crate::dialogs::confirm(&mut app).unwrap();
    let it = app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().clone();
    let designcraft_doc::Content::Graphic(g) = &it.content else { panic!("placed graphic") };
    let want = 2.0 * designcraft_geom::units::PT_PER_MM;
    assert!((g.crop[0] - want).abs() < 1e-6, "cropTop 2 means 2 mm ({} pt), got {}", want, g.crop[0]);
}

#[test]
fn tab_and_presentation_hide_floating_panels_too() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    ctx.enable_accesskit();
    // The labels of the tabs the last pass drew, as the AccessKit tree names them: the dock has no hit ids to ask.
    let tabs = std::cell::RefCell::new(Vec::<String>::new());
    let frame = |app: &mut crate::DesignApp| {
        for _ in 0..2 {
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            });
            if let Some(update) = out.platform_output.accesskit_update.take() {
                let labels = update.nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::Tab);
                *tabs.borrow_mut() = labels.filter_map(|(_, node)| node.label().map(str::to_owned)).collect();
            }
            out.textures_delta.clear();
        }
    };
    // The docked panel's tab, and the tab of a floating panel group (a floating window draws its panel's tab too).
    let docked = || tabs.borrow().iter().any(|label| label == "Preflight");
    let toggles = [
        ("window.hidePanels", json!({}), json!({})),
        ("window.hidePanelsExceptTools", json!({}), json!({})),
        ("view.screenMode", json!({"mode": "presentation"}), json!({"mode": "normal"})),
    ];
    app.run("window.panel", json!({"panel": "preflight"})).unwrap();
    frame(&mut app);
    assert!(docked());
    for (id, hide, show) in &toggles {
        app.run(id, hide.clone()).unwrap();
        frame(&mut app);
        assert!(!docked(), "{id} hides the dock");
        app.run(id, show.clone()).unwrap();
        frame(&mut app);
        assert!(docked(), "{id} again brings it back");
    }
    app.run("window.floatPanel", json!({"panel": "preflight", "x": 400, "y": 200})).unwrap();
    frame(&mut app);
    assert!(app.ui.docking.as_ref().is_some_and(|layout| layout.floating.iter().any(|window| window.contains("preflight"))) && docked());
    for (id, hide, show) in &toggles {
        app.run(id, hide.clone()).unwrap();
        frame(&mut app);
        assert!(!docked(), "{id} hides the floating panel");
        app.run(id, show.clone()).unwrap();
        frame(&mut app);
        assert!(docked(), "{id} again brings it back");
    }
}

#[test]
fn tab_hides_panels_and_documents_cycle() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert_eq!(shortcut_of(&app, "window.hidePanels").as_deref(), Some("Tab"));
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 1);
    run_ui(&mut app, "window.hidePanelsExceptTools", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 2);
    run_ui(&mut app, "window.hidePanelsExceptTools", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    for _ in 0..3 {
        app.session.execute("file.new", &json!({})).unwrap();
    }
    assert_eq!(app.session.active_index(), Some(2));
    run_ui(&mut app, "window.nextDocument", &json!({})).unwrap().unwrap();
    assert_eq!(app.session.active_index(), Some(0));
    run_ui(&mut app, "window.previousDocument", &json!({})).unwrap().unwrap();
    assert_eq!(app.session.active_index(), Some(2));
}

#[test]
fn rotate_spread_view() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 3})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app);
    frame(&mut app);
    assert_eq!(run_ui(&mut app, "view.rotateSpread", &json!({"angle": 90})).unwrap().unwrap(), json!(90));
    frame(&mut app);
    // Only the spread in view turns: its canvas footprint swaps width and height.
    let d = app.session.active().unwrap().doc.clone();
    let turned: Vec<usize> = d.spreads.iter().enumerate().filter(|(_, sp)| sp.pages[0].view_rotation == 1).map(|(i, _)| i).collect();
    assert_eq!(turned.len(), 1);
    let layout = designcraft_tools::CanvasLayout::new(&d, false);
    let slot = layout.slots[turned[0]];
    let b = d.spreads[turned[0]].bounds();
    assert!((slot.bounds.width() - b.height()).abs() < 1e-6 && (slot.bounds.height() - b.width()).abs() < 1e-6);
    assert_eq!(checked(&app, "view.rotateSpread", &json!({"angle": 0})), Some(false));
    run_ui(&mut app, "view.rotateSpread", &json!({"angle": 0})).unwrap().unwrap();
    assert_eq!(checked(&app, "view.rotateSpread", &json!({"angle": 0})), Some(true));
    frame(&mut app);
}

#[test]
fn hand_tool_hold_starts_power_zoom() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, t: f64, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            time: Some(t),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app, 0.0, vec![]);
    frame(&mut app, 0.05, vec![]);
    app.select_tool("hand");
    let r = app.canvas_rect.unwrap();
    let p = r.center();
    let z0 = app.view().unwrap().zoom;
    frame(&mut app, 0.1, vec![egui::Event::PointerMoved(p)]);
    frame(
        &mut app,
        0.2,
        vec![egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
    );
    frame(&mut app, 0.4, vec![]);
    assert!(app.power_zoom.is_none(), "not yet");
    frame(&mut app, 0.8, vec![]);
    assert!(app.power_zoom.is_some(), "holding still starts Power Zoom");
    frame(
        &mut app,
        0.9,
        vec![egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
    );
    assert!(app.power_zoom.is_none());
    assert!((app.view().unwrap().zoom - z0).abs() < 1e-9, "back at the zoom it started from");
}

#[test]
fn middle_drag_pans_with_any_tool() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // A drawing tool: a primary drag would make a frame, a middle drag must not.
    app.select_tool("rectangleFrame");
    let p = app.canvas_rect.unwrap().center();
    let v0 = *app.view().unwrap();
    let items = |app: &crate::DesignApp| app.session.active().unwrap().doc.spreads.iter().map(|s| s.items.len()).sum::<usize>();
    let items0 = items(&app);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: Default::default() };
    frame(&mut app, vec![egui::Event::PointerMoved(p), button(p, true)]);
    for i in 1..=8 {
        frame(&mut app, vec![egui::Event::PointerMoved(p + egui::vec2(10.0 * i as f32, 5.0 * i as f32))]);
    }
    frame(&mut app, vec![button(p + egui::vec2(80.0, 40.0), false)]);
    let v = *app.view().unwrap();
    assert!((v.zoom - v0.zoom).abs() < 1e-9, "panning keeps the zoom");
    assert!(v.origin.x < v0.origin.x && v.origin.y < v0.origin.y, "dragging right/down moves the view: {v0:?} -> {v:?}");
    assert_eq!(items(&app), items0, "the tool saw nothing");
}

fn command_modifier() -> egui::Modifiers {
    if cfg!(target_os = "macos") { egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND } else { egui::Modifiers::CTRL | egui::Modifiers::COMMAND }
}

#[test]
fn layout_menu_goes_through_pages_and_spreads_with_their_shortcuts() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key, modifiers: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    let page = |app: &crate::DesignApp| crate::canvas::current_page(app).unwrap();
    let spread = |app: &crate::DesignApp| {
        let st = app.session.active().unwrap();
        crate::canvas::current_slot(app, &designcraft_tools::layout::CanvasLayout::new(&st.doc, false)).unwrap()
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // The Layout menu lists them, as InDesign's does, before Go to Page.
    let layout = MENUS.iter().find(|m| m.0 == "Layout").unwrap().1;
    let at = |id: &str| layout.iter().position(|e| e.starts_with(&format!("ui:{id}"))).unwrap();
    assert!(at("view.firstPage") < at("view.previousPage"));
    assert!(at("view.previousPage") < at("view.nextPage"));
    assert!(at("view.nextPage") < at("view.lastPage"));
    assert!(at("view.lastPage") < at("view.nextSpread"));
    assert!(at("view.nextSpread") < at("view.previousSpread"));
    assert!(at("view.previousSpread") < at("view.goToPage"));
    let shift = egui::Modifiers::SHIFT;
    let cmd_shift = command_modifier() | egui::Modifiers::SHIFT;
    let alt = egui::Modifiers::ALT;
    // Pages 1 | 2-3 | 4-5 | 6-7.
    frame(&mut app, key(egui::Key::PageDown, shift));
    assert_eq!(page(&app), 1, "Next Page");
    frame(&mut app, key(egui::Key::PageDown, shift));
    assert_eq!(page(&app), 2, "Next Page goes to the right page of the spread");
    frame(&mut app, key(egui::Key::PageUp, shift));
    assert_eq!(page(&app), 1, "Previous Page");
    frame(&mut app, key(egui::Key::PageDown, cmd_shift));
    assert_eq!(page(&app), 6, "Last Page");
    frame(&mut app, key(egui::Key::PageDown, shift));
    assert_eq!(page(&app), 6, "Next Page stops at the last page");
    frame(&mut app, key(egui::Key::PageUp, cmd_shift));
    assert_eq!(page(&app), 0, "First Page");
    frame(&mut app, key(egui::Key::PageUp, shift));
    assert_eq!(page(&app), 0, "Previous Page stops at the first page");
    frame(&mut app, key(egui::Key::PageDown, alt));
    assert_eq!(spread(&app), 1, "Next Spread");
    frame(&mut app, key(egui::Key::PageDown, alt));
    frame(&mut app, key(egui::Key::PageDown, alt));
    frame(&mut app, key(egui::Key::PageDown, alt));
    assert_eq!(spread(&app), 3, "Next Spread stops at the last spread");
    frame(&mut app, key(egui::Key::PageUp, alt));
    assert_eq!(spread(&app), 2, "Previous Spread");
    // The spread is centred, the zoom kept.
    let zoom = app.view().unwrap().zoom;
    app.run("view.previousSpread", json!({})).unwrap();
    let st = app.session.active().unwrap();
    let slot = designcraft_tools::layout::CanvasLayout::new(&st.doc, false).slots[1];
    let (v, r) = (*app.view().unwrap(), app.canvas_rect.unwrap());
    let centre = (v.origin.x + r.width() as f64 / 2.0 / v.zoom, v.origin.y + r.height() as f64 / 2.0 / v.zoom);
    assert!((centre.0 - slot.bounds.center().x).abs() < 1e-6 && (centre.1 - slot.bounds.center().y).abs() < 1e-6);
    assert_eq!(v.zoom, zoom);
}

#[test]
fn go_back_and_go_forward_retrace_the_pages_viewed() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key, modifiers: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    let page = |app: &crate::DesignApp| crate::canvas::current_page(app).unwrap();
    let can = |app: &crate::DesignApp| (menu_enabled(app, "view.goBack"), menu_enabled(app, "view.goForward"));
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // In the Layout menu after Go to Page.
    let layout = MENUS.iter().find(|m| m.0 == "Layout").unwrap().1;
    let at = |id: &str| layout.iter().position(|e| *e == format!("ui:{id}")).unwrap();
    assert_eq!(at("view.goBack"), at("view.goToPage") + 1);
    assert_eq!(at("view.goForward"), at("view.goBack") + 1);
    assert_eq!(can(&app), (false, false), "one page viewed: nowhere to go");
    let cmd = command_modifier();
    let cmd_shift = egui::Modifiers { shift: true, ..cmd };
    let shift = egui::Modifiers::SHIFT;
    // Pages viewed: 1, 5, 7.
    app.run("view.goToPage", json!({"page": 5})).unwrap();
    frame(&mut app, vec![]);
    frame(&mut app, key(egui::Key::PageDown, cmd_shift));
    assert_eq!(page(&app), 6);
    frame(&mut app, vec![]);
    assert_eq!(can(&app), (true, false));
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(page(&app), 4, "Go Back");
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(page(&app), 0, "Go Back again");
    frame(&mut app, vec![]);
    assert_eq!(can(&app), (false, true), "back at the first page viewed");
    frame(&mut app, key(egui::Key::PageDown, cmd));
    assert_eq!(page(&app), 4, "Go Forward");
    frame(&mut app, key(egui::Key::PageDown, cmd));
    assert_eq!(page(&app), 6, "Go Forward again");
    frame(&mut app, vec![]);
    assert_eq!(can(&app), (true, false));
    // After going back, viewing another page drops the pages ahead.
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(page(&app), 4);
    frame(&mut app, key(egui::Key::PageDown, shift));
    assert_eq!(page(&app), 5, "Next Page");
    frame(&mut app, vec![]);
    assert_eq!(can(&app), (true, false), "nothing ahead after a new page");
    frame(&mut app, key(egui::Key::PageDown, cmd));
    assert_eq!(page(&app), 5, "Go Forward does nothing");
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(page(&app), 4, "Go Back returns to the page before Next Page");
}

#[test]
fn go_back_waits_for_the_view_to_be_fitted() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app);
    frame(&mut app);
    app.run("view.goToPage", json!({"page": 5})).unwrap();
    frame(&mut app);
    assert!(menu_enabled(&app, "view.goBack"));
    // Leaving parent pages through the Pages panel: the canvas refits on the next frame.
    app.view_mut().unwrap().fitted = false;
    assert!(!menu_enabled(&app, "view.goBack"), "the refit would replace where Go Back went");
    crate::canvas::go_through_history(&mut app, -1);
    frame(&mut app);
    assert!(menu_enabled(&app, "view.goBack"), "the unfitted Go Back used no history entry");
}

#[test]
fn next_spread_at_the_last_spread_is_no_jump() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key, modifiers: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    let page = |app: &crate::DesignApp| crate::canvas::current_page(app).unwrap();
    let cmd = command_modifier();
    let alt = egui::Modifiers::ALT;
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // Pages 1 | 2-3 | 4-5 | 6-7: page 6 is the left page of the last spread.
    app.run("view.goToPage", json!({"page": 6})).unwrap();
    frame(&mut app, vec![]);
    assert_eq!(page(&app), 5);
    // Next Spread has no spread to go to; centring the last one moves the view to its fold.
    frame(&mut app, key(egui::Key::PageDown, alt));
    frame(&mut app, key(egui::Key::PageDown, alt));
    assert_ne!(page(&app), 5, "the view moved to the right page");
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(page(&app), 0, "Go Back returns to the page before Go to Page");
    assert!(!menu_enabled(&app, "view.goBack"));
}

#[test]
fn go_back_returns_to_the_view_a_jump_left_and_scrolling_adds_no_entry() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key, modifiers: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    let spread = |app: &crate::DesignApp| {
        let st = app.session.active().unwrap();
        crate::canvas::current_slot(app, &designcraft_tools::layout::CanvasLayout::new(&st.doc, false)).unwrap()
    };
    let cmd = command_modifier();
    let alt = egui::Modifiers::ALT;
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // Pages 1 | 2-3 | 4-5 | 6-7. Spread 2-3 fitted: the view centre is on the fold.
    frame(&mut app, key(egui::Key::PageDown, alt));
    app.run("view.fitSpread", json!({})).unwrap();
    frame(&mut app, vec![]);
    let before = *app.view().unwrap();
    frame(&mut app, key(egui::Key::PageDown, alt));
    assert_eq!(spread(&app), 2, "Next Spread");
    frame(&mut app, key(egui::Key::PageUp, cmd));
    let v = *app.view().unwrap();
    assert!((v.origin - before.origin).hypot() < 1e-6, "Go Back shows the spread as it was: {:?} vs {:?}", v.origin, before.origin);
    assert_eq!(v.zoom, before.zoom);
    // Zoomed in after the jump: Go Back keeps the magnification in use, as InDesign's does, and
    // centres the same place.
    let centre = |app: &crate::DesignApp| {
        let (v, r) = (app.view().unwrap(), app.canvas_rect.unwrap());
        designcraft_geom::Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, v.origin.y + r.height() as f64 / 2.0 / v.zoom)
    };
    let place = centre(&app);
    frame(&mut app, key(egui::Key::PageDown, alt));
    app.run("view.zoomIn", json!({})).unwrap();
    let zoomed = app.view().unwrap().zoom;
    assert!(zoomed > before.zoom);
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(app.view().unwrap().zoom, zoomed, "the zoom in use is kept");
    assert!((centre(&app) - place).hypot() < 1e-6, "the same place: {:?} vs {place:?}", centre(&app));
    // Scrolling down two spreads is not a jump: Go Forward keeps its page, and Go Back skips
    // from where the scroll ended straight to the page before the first jump.
    let slots = designcraft_tools::layout::CanvasLayout::new(&app.session.active().unwrap().doc, false).slots;
    app.view_mut().unwrap().origin.y += slots[3].bounds.center().y - slots[1].bounds.center().y;
    frame(&mut app, vec![]);
    assert_eq!(spread(&app), 3);
    assert!(menu_enabled(&app, "view.goForward"), "scrolling kept the page ahead");
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(spread(&app), 0, "Go Back");
    assert!(!menu_enabled(&app, "view.goBack"), "the scroll added no entry");
    frame(&mut app, key(egui::Key::PageDown, cmd));
    assert_eq!(spread(&app), 3, "Go Forward returns to where the scroll ended");
    frame(&mut app, key(egui::Key::PageDown, cmd));
    assert_eq!(spread(&app), 2);
}

#[test]
fn go_back_after_presentation_returns_to_the_last_spread_presented() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key, modifiers: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    let spread = |app: &crate::DesignApp| {
        let st = app.session.active().unwrap();
        crate::canvas::current_slot(app, &designcraft_tools::layout::CanvasLayout::new(&st.doc, false)).unwrap()
    };
    let cmd = command_modifier();
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // Scrolled off the page's centre, so the place Go Back returns to is not just the page.
    let view = app.view_mut().unwrap();
    view.origin.x += 40.0;
    view.origin.y += 60.0;
    frame(&mut app, vec![]);
    assert_eq!(spread(&app), 0);
    let before = *app.view().unwrap();
    // Presentation goes on to spreads 1 and 2; leaving it puts spread 0 back as it was.
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    frame(&mut app, vec![]);
    frame(&mut app, key(egui::Key::ArrowRight, egui::Modifiers::NONE));
    frame(&mut app, key(egui::Key::ArrowRight, egui::Modifiers::NONE));
    assert_eq!(spread(&app), 2);
    app.run("view.screenMode", json!({"mode": "normal"})).unwrap();
    frame(&mut app, vec![]);
    assert_eq!(spread(&app), 0);
    assert!(!menu_enabled(&app, "view.goForward"));
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(spread(&app), 2, "Go Back shows the last spread presented");
    frame(&mut app, key(egui::Key::PageUp, cmd));
    assert_eq!(spread(&app), 0, "Go Back again, the view Presentation was entered from");
    let v = *app.view().unwrap();
    assert!((v.origin - before.origin).hypot() < 1e-6, "where it was: {:?} vs {:?}", v.origin, before.origin);
    assert!(!menu_enabled(&app, "view.goBack"), "the presentation is one jump: spread 1 isn't kept");
    frame(&mut app, key(egui::Key::PageDown, cmd));
    assert_eq!(spread(&app), 2, "Go Forward");
}

#[test]
fn presentation_shows_one_spread_and_goes_through_them_with_keys_and_clicks() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 7, "facingPages": true})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap();
    let id = app.session.active().unwrap().selection.items[0];
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() },
        ]
    };
    let click = |pos: egui::Pos2, modifiers: egui::Modifiers| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers },
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers },
        ]
    };
    let spread = |app: &crate::DesignApp| {
        let st = app.session.active().unwrap();
        crate::canvas::current_slot(app, &designcraft_tools::layout::CanvasLayout::new(&st.doc, false)).unwrap()
    };
    // The spread fills the screen: as wide or as tall as it, centred.
    let fills = |app: &crate::DesignApp| {
        let st = app.session.active().unwrap();
        let b = designcraft_tools::layout::CanvasLayout::new(&st.doc, false).slots[spread(app)].bounds;
        let (v, r) = (*app.view().unwrap(), app.canvas_rect.unwrap());
        let (w, h) = (b.width() * v.zoom, b.height() * v.zoom);
        let x0 = (b.x0 - v.origin.x) * v.zoom;
        let y0 = (b.y0 - v.origin.y) * v.zoom;
        ((w - r.width() as f64).abs() < 0.01 || (h - r.height() as f64).abs() < 0.01)
            && w <= r.width() as f64 + 0.01
            && h <= r.height() as f64 + 0.01
            && (x0 * 2.0 + w - r.width() as f64).abs() < 0.01
            && (y0 * 2.0 + h - r.height() as f64).abs() < 0.01
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    // The user's own view (zoomed in, scrolled) comes back after Presentation.
    let view = app.view_mut().unwrap();
    view.zoom = 2.0;
    view.origin.x += 150.0;
    view.origin.y += 300.0;
    let before = *app.view().unwrap();
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert_eq!(app.canvas_rect.unwrap().size(), egui::vec2(1400.0, 900.0), "the whole window");
    assert_eq!(spread(&app), 0);
    assert!(fills(&app));
    let bounds = app.session.active().unwrap().doc.item(id).unwrap().bounds();
    frame(&mut app, key(egui::Key::ArrowRight));
    frame(&mut app, vec![]);
    assert_eq!(spread(&app), 1, "Right Arrow shows the next spread");
    assert!(fills(&app));
    assert_eq!(app.session.active().unwrap().doc.item(id).unwrap().bounds(), bounds, "the arrow doesn't nudge the selection");
    frame(&mut app, key(egui::Key::PageDown));
    assert_eq!(spread(&app), 2, "Page Down");
    frame(&mut app, key(egui::Key::ArrowLeft));
    assert_eq!(spread(&app), 1, "Left Arrow");
    frame(&mut app, key(egui::Key::End));
    assert_eq!(spread(&app), 3, "End");
    frame(&mut app, key(egui::Key::ArrowRight));
    assert_eq!(spread(&app), 3, "the last spread stays");
    frame(&mut app, key(egui::Key::Home));
    assert_eq!(spread(&app), 0, "Home");
    frame(&mut app, key(egui::Key::PageUp));
    assert_eq!(spread(&app), 0, "the first spread stays");
    let c = app.canvas_rect.unwrap().center();
    frame(&mut app, click(c, egui::Modifiers::NONE));
    frame(&mut app, vec![]);
    assert_eq!(spread(&app), 1, "a click shows the next spread");
    assert!(fills(&app));
    frame(&mut app, click(c, egui::Modifiers::SHIFT));
    frame(&mut app, vec![]);
    assert_eq!(spread(&app), 0, "Shift-click the previous one");
    assert_eq!(app.session.active().unwrap().selection.items, vec![id], "clicks don't select");
    assert_eq!(app.session.tool_id(), "selection");
    // Out of Presentation, the view is the one it was entered from, and the arrow keys nudge
    // again.
    app.run("view.screenMode", json!({"mode": "normal"})).unwrap();
    assert_eq!(*app.view().unwrap(), before);
    frame(&mut app, vec![]);
    frame(&mut app, key(egui::Key::ArrowRight));
    assert_ne!(app.session.active().unwrap().doc.item(id).unwrap().bounds(), bounds);
}

#[test]
fn tool_shortcuts_work_after_drawing_on_the_canvas() {
    // Clicking the canvas gives it keyboard focus; single-key tool shortcuts must still switch
    // tools without pressing Esc first (#1).
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() },
        ]
    };
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    frame(&mut app, key(egui::Key::F));
    assert_eq!(app.session.tool_id(), "rectangleFrame");
    // Draw a frame.
    let a = app.canvas_rect.unwrap().center();
    let b = a + egui::vec2(120.0, 80.0);
    frame(&mut app, vec![egui::Event::PointerMoved(a), button(a, true)]);
    for i in 1..=4 {
        frame(&mut app, vec![egui::Event::PointerMoved(a + (b - a) * (i as f32 / 4.0))]);
    }
    frame(&mut app, vec![button(b, false)]);
    frame(&mut app, vec![]);
    assert!(app.session.active().is_some_and(|d| !d.selection.items.is_empty()), "drew a frame");
    frame(&mut app, key(egui::Key::V));
    assert_eq!(app.session.tool_id(), "selection", "V switches tools straight after drawing");
    frame(&mut app, key(egui::Key::F));
    assert_eq!(app.session.tool_id(), "rectangleFrame");
}

/// The canvas is the window's default key target: with nothing else focused it takes egui focus, so the craft UI runtime
/// leaves Escape, Tab and the clipboard events in egui's input for the app, as it does once a click focused the canvas.
#[test]
fn the_canvas_takes_egui_focus_when_nothing_else_has_it() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    assert!(ctx.memory(|memory| memory.focused()).is_none());
    for _ in 0..3 {
        frame(&mut app);
    }
    assert!(ctx.memory(|memory| memory.focused()).is_some(), "the canvas holds egui focus");
    // Escape reaches the app's own code and leaves Presentation.
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    frame(&mut app);
    let escape = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
        events: vec![escape(true), escape(false)],
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    out.textures_delta.clear();
    assert_ne!(app.ui.screen_mode, ScreenMode::Presentation, "Escape left Presentation");
}

/// One pass of the whole window with `events`, as the screen mode and Presentation key tests run it.
fn key_frame(ctx: &egui::Context, app: &mut crate::DesignApp, events: Vec<egui::Event>) {
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

/// A press and release of `k` with `modifiers`.
fn key_press(k: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![
        egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
        egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
    ]
}

#[test]
fn screen_mode_and_presentation_keys() {
    // Presentation hides every control, so the keyboard must get out of it (#493). Its own keys
    // (B, W, G) must not reach the shortcuts outside it, such as W's Preview toggle (#2455).
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "graphic"})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| key_frame(&ctx, app, events);
    let key = key_press;
    let selected = |app: &crate::DesignApp| app.session.active().map(|d| d.selection.items.len()).unwrap_or(0);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    app.run("view.screenMode", json!({"mode": "preview"})).unwrap();
    app.select_tool("rectangleFrame");
    assert_eq!(selected(&app), 1, "the new frame is selected");

    frame(&mut app, key(egui::Key::W, egui::Modifiers::SHIFT));
    assert_eq!(app.ui.screen_mode, ScreenMode::Presentation, "Shift+W enters Presentation");
    assert_eq!(app.session.tool_id(), "rectangleFrame", "Shift+W is not a tool shortcut");
    frame(&mut app, key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.ui.screen_mode, ScreenMode::Preview, "Esc returns to the mode Presentation was entered from");
    assert_eq!(app.session.tool_id(), "rectangleFrame", "Esc only left Presentation");
    assert_eq!(selected(&app), 1, "Esc only left Presentation");

    frame(&mut app, key(egui::Key::W, egui::Modifiers::SHIFT));
    frame(&mut app, key(egui::Key::W, egui::Modifiers::SHIFT));
    assert_eq!(app.ui.screen_mode, ScreenMode::Preview, "Shift+W leaves Presentation for the previous mode");

    // In Presentation, B, W and G set the background, and nothing else sees the press.
    use crate::PresentationBackground as Bg;
    frame(&mut app, key(egui::Key::W, egui::Modifiers::SHIFT));
    for (k, bg) in [(egui::Key::W, Bg::White), (egui::Key::G, Bg::Gray), (egui::Key::B, Bg::Black)] {
        frame(&mut app, key(k, egui::Modifiers::NONE));
        assert_eq!(app.ui.presentation_background, bg, "{k:?} in Presentation");
        assert_eq!(app.ui.screen_mode, ScreenMode::Presentation, "{k:?} stays in Presentation");
        assert_eq!(app.session.tool_id(), "rectangleFrame", "{k:?} is not a tool shortcut in Presentation");
    }
    assert_eq!(app.run("view.presentationBackground", json!({"color": "gray"})), Ok(json!("gray")));
    assert!(app.run("view.presentationBackground", json!({"color": "red"})).is_err());
    assert_eq!(app.ui.presentation_background, Bg::Gray, "a colour it doesn't know changes nothing");
    frame(&mut app, key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.ui.screen_mode, ScreenMode::Preview, "Esc returns to the mode Presentation was entered from");

    // Outside Presentation, W switches between Normal and Preview.
    frame(&mut app, key(egui::Key::W, egui::Modifiers::NONE));
    assert_eq!(app.ui.screen_mode, ScreenMode::Normal, "W leaves Preview for Normal");
    frame(&mut app, key(egui::Key::W, egui::Modifiers::NONE));
    assert_eq!(app.ui.screen_mode, ScreenMode::Preview, "W goes from Normal to Preview");
    assert_eq!(app.ui.presentation_background, Bg::Gray, "W outside Presentation leaves its background");
    // Back to Normal, where Esc's usual meaning is checked.
    frame(&mut app, key(egui::Key::W, egui::Modifiers::NONE));

    // Outside Presentation, Esc keeps its usual meaning.
    frame(&mut app, key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.ui.screen_mode, ScreenMode::Normal);
    assert_eq!(app.session.tool_id(), "selection");
}

#[test]
fn presentation_is_for_viewing() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "graphic"})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| key_frame(&ctx, app, events);
    let key = key_press;
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);

    // Presentation is for viewing: a tool key, Undo by key or menu bar and Show/Hide Guides do nothing there; a display
    // quality shortcut still works.
    let frames = |app: &crate::DesignApp| app.session.active().map_or(0, |d| d.doc.spreads.iter().map(|s| s.items.len()).sum::<usize>());
    let count = frames(&app);
    frame(&mut app, key(egui::Key::W, egui::Modifiers::SHIFT));
    let guides = app.ui.guides;
    let tool = app.session.tool_id().to_string();
    frame(&mut app, key(egui::Key::P, egui::Modifiers::NONE));
    frame(&mut app, key(egui::Key::Z, command_modifier()));
    crate::menus::activate_native(&mut app, &ctx, "edit.undo", &Value::Null);
    frame(&mut app, key(egui::Key::Semicolon, command_modifier()));
    frame(&mut app, key(egui::Key::Z, command_modifier() | egui::Modifiers::ALT | egui::Modifiers::SHIFT));
    assert_eq!(app.session.tool_id(), tool, "P picks no tool in Presentation");
    assert_eq!(frames(&app), count, "Undo doesn't run in Presentation");
    assert_eq!(app.ui.guides, guides, "Show/Hide Guides doesn't run in Presentation");
    assert_eq!(app.ui.display_quality, designcraft_render::DisplayQuality::Fast, "Fast Display runs in Presentation");
    assert!(!native_menu_enabled(&app, &ctx, "edit.undo"), "the menu bar greys Undo in Presentation");
    assert!(native_menu_enabled(&app, &ctx, "view.zoomIn"), "and keeps the viewing items");
    assert!(!native_menu_enabled(&app, &ctx, "view.rotateSpread"), "but not Rotate Spread, which is saved with the document");
    // Two Esc presses in one pass leave once.
    let mut escapes = key(egui::Key::Escape, egui::Modifiers::NONE);
    escapes.extend(key(egui::Key::Escape, egui::Modifiers::NONE));
    frame(&mut app, escapes);
    assert_eq!(app.ui.screen_mode, ScreenMode::Normal, "a second Esc doesn't enter Presentation again");
    // A tool key after Shift+W in the same pass comes once Presentation has begun.
    let mut enter_then_tool = key(egui::Key::W, egui::Modifiers::SHIFT);
    enter_then_tool.extend(key(egui::Key::P, egui::Modifiers::NONE));
    frame(&mut app, enter_then_tool);
    assert_eq!(app.ui.screen_mode, ScreenMode::Presentation);
    assert_eq!(app.session.tool_id(), tool, "P after Shift+W in one pass picks no tool");
    frame(&mut app, key(egui::Key::Escape, egui::Modifiers::NONE));
    frame(&mut app, key(egui::Key::Z, command_modifier()));
    assert!(frames(&app) < count, "Undo runs once Presentation ends");

    // A text caret from before Presentation types nothing there: Shift+W still leaves it.
    let made = app.run("frame.create", json!({"rect": [36, 236, 300, 400], "content": "text"})).unwrap();
    app.session.set_tool("type");
    app.run("text.select", json!({"story": made["story"].as_u64().unwrap(), "anchor": 0, "focus": 0})).unwrap();
    assert!(app.session.wants_text());
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    frame(&mut app, key(egui::Key::W, egui::Modifiers::SHIFT));
    assert_eq!(app.ui.screen_mode, ScreenMode::Normal, "Shift+W leaves Presentation with a text caret");
}

#[test]
fn cmd_plus_zooms_the_canvas_not_the_window() {
    // A German keyboard has its own + key, so Cmd+= arrives as Plus; it must zoom the canvas like
    // Cmd+- does, not hand the key to egui's whole-window zoom.
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key, modifiers: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let scale = ctx.zoom_factor();
    for (k, m, zooms_in) in [
        (egui::Key::Plus, egui::Modifiers::COMMAND, true),
        (egui::Key::Plus, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, true),
        (egui::Key::Equals, egui::Modifiers::COMMAND, true),
        (egui::Key::Minus, egui::Modifiers::COMMAND, false),
    ] {
        let z0 = app.view().unwrap().zoom;
        frame(&mut app, key(k, m));
        frame(&mut app, vec![]);
        let z = app.view().unwrap().zoom;
        assert!(if zooms_in { z > z0 } else { z < z0 }, "{k:?} {m:?}: {z0} -> {z}");
        assert_eq!(ctx.zoom_factor(), scale, "{k:?} {m:?} leaves the UI scale alone");
    }
    // With a native menu (macOS) its accelerator takes Cmd+= itself, but never sees the Plus key
    // standing in for = (#781).
    app.native_shortcuts.insert("view.zoomIn".to_string(), shortcut_of(&app, "view.zoomIn").unwrap());
    for (k, m, zooms_in) in [
        (egui::Key::Plus, egui::Modifiers::COMMAND, true),
        (egui::Key::Plus, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, true),
        (egui::Key::Equals, egui::Modifiers::COMMAND, false),
    ] {
        let z0 = app.view().unwrap().zoom;
        frame(&mut app, key(k, m));
        frame(&mut app, vec![]);
        let z = app.view().unwrap().zoom;
        assert_eq!(z > z0, zooms_in, "native menu, {k:?} {m:?}: {z0} -> {z}");
    }
    // A shortcut the user set runs here until the native menu bar carries it as its key
    // equivalent; then only the bar runs it, once.
    run_ui(&mut app, "window.setShortcut", &json!({"id": "view.zoomOut", "shortcut": "Cmd+9"})).unwrap().unwrap();
    let zooms_out = |app: &mut crate::DesignApp, k: egui::Key| {
        let z0 = app.view().unwrap().zoom;
        frame(app, key(k, egui::Modifiers::COMMAND));
        frame(app, vec![]);
        app.view().unwrap().zoom < z0
    };
    assert!(zooms_out(&mut app, egui::Key::Num9), "no native bar: the app runs it");
    app.native_shortcuts.insert("view.zoomOut".to_string(), "Cmd+9".to_string());
    assert!(!zooms_out(&mut app, egui::Key::Num9), "the bar's key equivalent runs only there");
    // A second binding of a command whose first the bar holds runs here.
    let cmd = craft_keymap::CommandRef::new("view.zoomOut");
    let bindings = ["Cmd+F11", "Cmd+9"].map(|s| craft_keymap::Binding::parse(s).unwrap()).to_vec();
    app.keymap.set_bindings(&cmd, bindings, craft_keymap::Policy::Steal).unwrap();
    app.ui.shortcuts = app.keymap.overrides().clone();
    app.native_shortcuts.insert("view.zoomOut".to_string(), "Cmd+F11".to_string());
    assert!(!zooms_out(&mut app, egui::Key::F11), "the bar runs its own key");
    assert!(zooms_out(&mut app, egui::Key::Num9), "the second binding runs in the app");
}

#[test]
fn an_option_shortcut_the_mac_menu_bar_cannot_take_runs_in_the_app() {
    use egui::{Key, Modifiers};
    // ⌥⇧P types ∏ on macOS, so the window takes the key before the menu bar sees it (#2710):
    // the bar carries no such key equivalent, and the app runs it.
    assert!(!crate::menus::native_key_equivalent("Alt+Shift+P"));
    assert!(!crate::menus::native_key_equivalent("Alt+1"));
    assert!(!crate::menus::native_key_equivalent("Alt+Space"));
    assert!(!crate::menus::native_key_equivalent("Shift+P"));
    for sc in ["Cmd+Shift+P", "Ctrl+P", "Cmd+Alt+P", "Alt+Shift+F11", "Alt+PageDown"] {
        assert!(crate::menus::native_key_equivalent(sc), "{sc}");
    }
    let ctx = crate::test_window::context();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
    app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
    run_ui(&mut app, "window.setShortcut", &json!({"id": "type.fillWithPlaceholder", "shortcut": "Alt+Shift+P"})).unwrap().unwrap();
    // The macOS menu bar, as `NativeMenu` builds it.
    app.native_menu = true;
    for id in ["type.fillWithPlaceholder", "view.zoomIn"] {
        let sc = shortcut_of(&app, id).unwrap();
        if crate::menus::native_key_equivalent(&sc) {
            app.native_shortcuts.insert(id.to_string(), sc);
        }
    }
    assert!(app.native_shortcuts.contains_key("view.zoomIn"));
    assert_eq!(app.session.tool_id(), "selection");
    native_frame(&mut app, &ctx, vec![], None);
    native_frame(&mut app, &ctx, vec![], None);
    press(&mut app, &ctx, Key::P, Modifiers::ALT | Modifiers::SHIFT);
    assert!(!story_text(&app, &frame["story"]).is_empty(), "⌥⇧P fills the selected frame with placeholder text");
}

/// One frame of the whole window as the desktop app runs it: the raw-input hook first, which gives the framework's
/// board the commands Quick Apply lists (its palette resolves and picks them there), then the app's logic and ui.
fn quick_apply_frame(app: &mut crate::DesignApp, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
    let mut input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out
}

#[test]
fn the_quick_apply_shortcut_opens_it_without_running_an_entry() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    // The shipping host runs the raw-input hook before every pass (`quick_apply_frame`).
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        quick_apply_frame(app, &ctx, events);
    };
    let cmd_return =
        |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    frame(&mut app, vec![cmd_return(true), cmd_return(false)]);
    frame(&mut app, vec![]);
    assert_eq!(app.ui.palette.as_deref(), Some(""), "Quick Apply stays open");
    let dialog = |app: &crate::DesignApp| app.ui.dialog.as_ref().map(|d| d.id.clone());
    assert_eq!(dialog(&app), None, "the first entry (Document…, the New Document dialog) didn't run");
    // Pressing the shortcut again, or holding it until it repeats, doesn't run it either.
    frame(&mut app, vec![cmd_return(true), cmd_return(false)]);
    let repeat = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: true, modifiers: egui::Modifiers::COMMAND };
    frame(&mut app, vec![repeat, cmd_return(false)]);
    assert_eq!(app.ui.palette.as_deref(), Some(""), "Quick Apply stays open");
    assert_eq!(dialog(&app), None, "a second ⌘Return or a repeat doesn't run the first entry");
    // A plain Return still does.
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(&mut app, vec![enter(true), enter(false)]);
    // The palette's list takes the Return the field hands it in the next pass.
    frame(&mut app, vec![]);
    assert_eq!(app.ui.palette, None, "Return runs the first entry and closes Quick Apply");
    // Document… runs what ⌘N and File › New › Document… run, the New Document dialog (`listed_command`), rather than
    // making a bare document.
    assert_eq!(dialog(&app).as_deref(), Some("newDocument"));
    assert_eq!(app.session.documents().len(), 1);
}

/// The x of the last text shape that reads `label`: the palette is painted last, over anything else with the same text.
fn label_x(shapes: &[egui::epaint::ClippedShape], label: &str) -> Option<f32> {
    shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.x),
        _ => None,
    })
}

#[test]
fn quick_apply_rows_are_left_aligned() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("style.paragraph.create", &json!({"name": "Group Heading"})).unwrap();
    app.ui.palette = Some(String::new());
    let ctx = crate::test_window::context();
    for _ in 0..3 {
        quick_apply_frame(&mut app, &ctx, vec![]);
    }
    // A style's row shows its kind at the end; a command's row here shows nothing there (the palette shows a command's
    // chord from the framework's board, where the app's commands have none).
    quick_apply_frame(&mut app, &ctx, vec![egui::Event::Text("group".into())]);
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = quick_apply_frame(&mut app, &ctx, vec![]).shapes;
    }
    let group = crate::i18n::tr(&app.ui.language, "Group");
    let (a, b) = (label_x(&shapes, "Group Heading").expect("the style's row"), label_x(&shapes, group).expect("the command's row"));
    assert!((a - b).abs() < 0.5, "Group Heading at x {a}, {group:?} at x {b}");
}

/// Quick Apply finds a document's style by name and applies it to the selection.
#[test]
fn quick_apply_applies_a_style_it_finds() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [36, 36, 136, 136], "content": "unassigned"})).unwrap();
    app.session.execute("style.object.create", &json!({"name": "Magenta Box"})).unwrap();
    let b = app.session.execute("frame.create", &json!({"rect": [200, 36, 300, 136], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    app.ui.palette = Some(String::new());
    let ctx = crate::test_window::context();
    for _ in 0..3 {
        quick_apply_frame(&mut app, &ctx, vec![]);
    }
    quick_apply_frame(&mut app, &ctx, vec![egui::Event::Text("magenta".into())]);
    quick_apply_frame(&mut app, &ctx, vec![]);
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    quick_apply_frame(&mut app, &ctx, vec![enter(true), enter(false)]);
    quick_apply_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.ui.palette, None, "picking closes Quick Apply");
    let item = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().object_style.clone();
    assert_eq!(item, "Magenta Box");
}

/// A style is a command of its own on the framework's board, whose id holds no space; picking it runs the style's apply
/// command with its name. Other picks run as the menus run them, a searched command with `{}`.
#[test]
fn quick_apply_style_commands_name_their_style() {
    for (apply, name) in [("style.paragraph.apply", "Body Copy"), ("style.character.apply", "Über_ité.2"), ("style.object.apply", "[x] y")] {
        let command = style_command(apply, name);
        assert!(!command.id.chars().any(char::is_whitespace), "{}", command.id);
        assert_eq!(picked_run(&command), (apply.to_owned(), json!({ "name": name })));
    }
    assert_eq!(picked_run(&craft_keymap::CommandRef::new("app.preferences")), ("app.preferences".to_owned(), json!({})));
    assert_eq!(picked_run(&crate::keys::tool("pen")), ("tool.select".to_owned(), json!({"tool": "pen"})));
}

/// Quick Apply lists File › New › Document…, Open…, Save, Save As… and Place… as the UI commands their keys and menu
/// rows run, so each row shows its key, as Close (an engine command no UI command stands in for) does.
#[test]
fn quick_apply_rows_show_the_keys_of_the_file_commands() {
    use super::quick_apply::listed_command;
    let stand_ins = [
        ("file.new", "app.newDocumentDialog"),
        ("file.open", "app.openDialog"),
        ("file.save", "app.save"),
        ("file.saveAs", "app.saveDialog"),
        ("file.place", "app.placeDialog"),
        ("file.close", "file.close"),
        ("file.revert", "file.revert"),
        ("app.preferences", "app.preferences"),
    ];
    for (id, listed) in stand_ins {
        assert_eq!(listed_command(id), listed, "{id}");
    }
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.ui.palette = Some(String::new());
    let ctx = crate::test_window::context();
    for _ in 0..3 {
        quick_apply_frame(&mut app, &ctx, vec![]);
    }
    for (_, listed) in stand_ins.iter().take(6) {
        let command = craft_keymap::CommandRef::new(*listed);
        assert!(craft_ui::runtime::commands::chord(&ctx, &command).is_some(), "Quick Apply's row for {listed} shows no key");
    }
}

#[test]
fn copy_and_paste_keys_work_for_objects_without_a_native_menu() {
    // Without a native menu the paste key arrives only as a paste event (#164, #185); while the
    // system clipboard holds the object copy, the text it brings is not pasted.
    let (clip, services) = crate::test_clipboard::fake_clipboard(Some("older text"), None);
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), services);
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
        out.platform_output.commands
    };
    let count = |app: &crate::DesignApp| app.session.active().unwrap().doc.spreads[0].items.len();
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let id = app.session.execute("frame.create", &json!({"rect": [72, 72, 200, 160]})).unwrap()["id"].clone();
    app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
    let n = count(&app);
    frame(&mut app, vec![egui::Event::Copy]);
    app.finish_copy();
    assert!(clip.borrow().written.last().is_some_and(|f| f.pdf.is_some() && f.png.is_some()), "copying objects writes their formats");
    let copied = "older text".to_string();
    let journal = app.session.journal.len();
    frame(&mut app, vec![egui::Event::Paste(copied.clone())]);
    assert_eq!(count(&app), n + 1, "the paste key pastes the copied rectangle; commands: {:?}", &app.session.journal[journal..]);

    // Pasting into text anchors the copied object; the clipboard's text isn't typed.
    let r = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "Hello"})).unwrap();
    let story = r["story"].as_u64().unwrap();
    app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
    app.session.execute("text.select", &json!({"story": story, "anchor": 5, "focus": 5})).unwrap();
    frame(&mut app, vec![egui::Event::Paste(copied.clone())]);
    // Shift pastes without formatting.
    frame(&mut app, vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT), egui::Event::Paste(copied)]);
    let text = app.session.active().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text.clone();
    assert!(text.starts_with("Hello") && !text.contains("older"), "{text:?}");
    assert!(text.contains(designcraft_doc::OBJECT_MARK), "{text:?}");
}

/// Cutting an object after copying text puts the object on the system clipboard, as copying one
/// does, so Paste at a caret anchors the object, not the older text.
#[test]
fn cutting_an_object_after_copying_text_pastes_the_object_at_a_caret_without_a_native_menu() {
    let (clip, services) = crate::test_clipboard::fake_clipboard(None, None);
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), services);
    app.session.execute("file.new", &json!({})).unwrap();
    // The window's context, with the craft UI runtime the whole interface needs, as the copy test above has it.
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
        out.platform_output.commands
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let source = app.session.execute("frame.create", &json!({"rect": [72, 72, 300, 160], "content": "text", "text": "old text"})).unwrap();
    let source = source["story"].as_u64().unwrap();
    let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
    let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
    app.session.execute("text.select", &json!({"story": source, "anchor": 0, "focus": 8})).unwrap();
    frame(&mut app, vec![egui::Event::Copy]);
    let rect = app.session.execute("frame.create", &json!({"rect": [72, 420, 122, 470]})).unwrap()["id"].as_u64().unwrap();
    app.session.execute("selection.set", &json!({"ids": [rect]})).unwrap();
    frame(&mut app, vec![egui::Event::Cut]);
    app.finish_copy();
    assert!(clip.borrow().written.last().is_some_and(|f| f.pdf.is_some() && f.text.is_none()), "the cut rectangle's formats");
    // The paste key brings the earlier text copy's text, as a clipboard that missed the cut would hold.
    let cut = "old text".to_string();
    assert!(app.session.active().unwrap().doc.item(designcraft_doc::ItemId(rect)).is_none(), "the rectangle was cut");
    app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
    app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    frame(&mut app, vec![egui::Event::Paste(cut)]);
    let d = app.session.active().unwrap();
    let story = d.doc.story(target).unwrap();
    assert_eq!(story.objects.len(), 1, "the cut rectangle is anchored: {:?}", story.text);
    assert!(story.text.contains(designcraft_doc::OBJECT_MARK) && story.text.ends_with("target"), "{:?}", story.text);
    assert!(!story.text.contains("old text"), "{:?}", story.text);
    d.doc.check().unwrap();
}

#[test]
fn paste_with_no_insertion_point_makes_a_text_frame_from_other_apps_text() {
    // #518: text copied in another app pastes as a new, selected text frame; while the system
    // clipboard holds an object copy, Paste pastes the objects. One paste each way, with and
    // without a native menu.
    let selected_text = |app: &crate::DesignApp| {
        let d = app.session.active().unwrap();
        let it = d.doc.item(*d.selection.items.first()?)?;
        Some(d.doc.story(it.text_frame()?.story)?.text.clone())
    };
    let ctx = crate::test_window::context();
    let (_, services) = crate::test_clipboard::fake_clipboard(Some("From elsewhere"), None);
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), services);
    app.session.execute("file.new", &json!({})).unwrap();
    native_frame(&mut app, &ctx, vec![], None);
    native_frame(&mut app, &ctx, vec![], None);
    // The paste keys without a native menu: a paste event.
    native_frame(&mut app, &ctx, vec![egui::Event::Paste("From elsewhere".into())], None);
    assert_eq!(document_items(&app), (1, 1), "pasted once");
    assert_eq!(selected_text(&app).as_deref(), Some("From elsewhere"));
    let id = app.session.execute("frame.create", &json!({"rect": [72, 72, 200, 160]})).unwrap()["id"].clone();
    app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
    native_frame(&mut app, &ctx, vec![egui::Event::Copy], None);
    native_frame(&mut app, &ctx, vec![egui::Event::Paste("From elsewhere".into())], None);
    assert_eq!(document_items(&app), (3, 1));
    assert_eq!(selected_text(&app), None, "the copied rectangle, not a text frame");

    // A native menu: Paste reads the system clipboard.
    let (clip, services) = crate::test_clipboard::fake_clipboard(Some("Menu text"), None);
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.session.execute("file.new", &json!({})).unwrap();
    native_frame(&mut app, &ctx, vec![], None);
    native_frame(&mut app, &ctx, vec![], None);
    native_frame(&mut app, &ctx, vec![], Some("edit.paste"));
    native_frame(&mut app, &ctx, vec![], None);
    assert_eq!(document_items(&app), (1, 1), "pasted once");
    assert_eq!(selected_text(&app).as_deref(), Some("Menu text"));
    // Objects copied since that text was copied paste as objects.
    let id = app.session.execute("frame.create", &json!({"rect": [72, 72, 200, 160]})).unwrap()["id"].clone();
    app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
    native_frame(&mut app, &ctx, vec![], Some("edit.copy"));
    app.finish_copy();
    native_frame(&mut app, &ctx, vec![], Some("edit.paste"));
    assert_eq!(document_items(&app), (3, 1));
    assert_eq!(selected_text(&app), None, "the copied rectangle, not a text frame");
    // Newer text from another app wins.
    crate::test_clipboard::copy_elsewhere(&clip, Some("Newer"), None);
    native_frame(&mut app, &ctx, vec![], Some("edit.paste"));
    assert_eq!(document_items(&app), (4, 1));
    assert_eq!(selected_text(&app).as_deref(), Some("Newer"));
}

#[test]
fn sample_scripts_run() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    for (name, text) in app.ui.scripts.clone() {
        let r = app.session.execute("script.run", &json!({"text": text}));
        assert!(r.is_ok(), "{name}: {r:?}");
    }
}

#[test]
fn new_window_shows_a_second_view() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app);
    assert_eq!(run_ui(&mut app, "window.newWindow", &json!({})).unwrap().unwrap(), json!(true));
    assert!(!app.split);
    frame(&mut app);
    frame(&mut app);
    // Pane 1 was drawn (its rect is held for it) and has its own view.
    assert!(app.other_pane.as_ref().and_then(|o| o.1).is_some() || app.pane == 1);
    app.switch_pane(1);
    assert!(app.view().is_some(), "the second window has a view");
    app.switch_pane(0);
    assert_eq!(checked(&app, "window.newWindow", &Value::Null), Some(true));
    run_ui(&mut app, "window.newWindow", &json!({"on": false})).unwrap().unwrap();
    frame(&mut app);
}

#[test]
fn panels_float_and_dock() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let r = run_ui(&mut app, "window.floatPanel", &json!({"panel": "swatches", "x": 50, "y": 60})).unwrap().unwrap();
    assert_eq!(r["floating"], json!(["swatches"]));
    let window = &app.ui.docking.as_ref().unwrap().floating[0];
    assert_eq!([window.rect.min.x, window.rect.min.y], [50.0, 60.0]);
    // Showing a floating panel leaves it where it is.
    run_ui(&mut app, "window.panel", &json!({"panel": "swatches"})).unwrap().unwrap();
    assert_eq!(app.ui.open_panel, None);
    let r = run_ui(&mut app, "window.dockPanel", &json!({"panel": "swatches"})).unwrap().unwrap();
    assert_eq!(r["floating"], json!([]));
    assert!(app.ui.docking.as_ref().unwrap().floating.is_empty());
    assert!(run_ui(&mut app, "window.floatPanel", &json!({"panel": "nope"})).unwrap().is_err());
    // Float-only panels (Type › Tabs) float as windows of the layout of their own, and Dock Panel closes them.
    let r = run_ui(&mut app, "window.floatPanel", &json!({"panel": "tabs", "x": 10, "y": 20})).unwrap().unwrap();
    assert_eq!(r["floating"], json!(["tabs"]));
    let window = app.ui.docking.as_ref().unwrap().floating.iter().find(|w| w.contains(&"tabs".to_string())).cloned().expect("Tabs floats");
    assert_eq!([window.rect.min.x, window.rect.min.y], [10.0, 20.0]);
    assert_eq!(window.panels().count(), 1, "alone in its window");
    run_ui(&mut app, "window.dockPanel", &json!({"panel": "tabs"})).unwrap().unwrap();
    assert!(crate::panel_docking::floating_panels(&app).is_empty());
    assert!(!app.ui.docking.as_ref().unwrap().contains(&"tabs".to_string()), "closed, not docked");
}

/// One frame as the desktop app runs it: queued synthetic input, then the native menu item
/// chosen during the frame (`menu`), then the app's logic and ui.
fn native_frame(app: &mut crate::DesignApp, ctx: &egui::Context, events: Vec<egui::Event>, menu: Option<&str>) -> egui::FullOutput {
    let mut input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    let mut menu = menu;
    let mut out = ctx.run_ui(input, |ui| {
        let ctx = ui.ctx().clone();
        if let Some(id) = menu.take() {
            activate_native(app, &ctx, id, &Value::Null);
        }
        app.logic(&ctx);
        app.ui(ui);
    });
    out.textures_delta.clear();
    out
}

/// A document with two frames, nothing selected, and Quick Apply's search field focused holding `text`, typed into it.
/// The query is the framework palette's own: a test reads it from the field (`focused_text`), not from `app.ui.palette`.
fn app_with_focused_field(ctx: &egui::Context, text: &str) -> crate::DesignApp {
    ctx.enable_accesskit();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [36, 36, 200, 200]})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [236, 36, 400, 200]})).unwrap();
    app.session.execute("edit.deselectAll", &json!({})).unwrap();
    app.ui.palette = Some(String::new());
    for _ in 0..3 {
        native_frame(&mut app, ctx, vec![], None);
    }
    if !text.is_empty() {
        native_frame(&mut app, ctx, vec![egui::Event::Text(text.into())], None);
    }
    let out = native_frame(&mut app, ctx, vec![], None);
    assert!(ctx.text_edit_focused());
    assert_eq!(focused_text(&out).unwrap_or_default(), text, "the field holds the typed text");
    app
}

/// The text of the field that has the keyboard, from the frame's AccessKit tree (the context needs AccessKit on).
fn focused_text(out: &egui::FullOutput) -> Option<String> {
    let update = out.platform_output.accesskit_update.as_ref()?;
    update.nodes.iter().find(|(id, _)| *id == update.focus).and_then(|(_, node)| node.value().map(str::to_owned))
}

fn field_selection(ctx: &egui::Context) -> Option<(usize, usize)> {
    let id = ctx.memory(|m| m.focused())?;
    let r = egui::TextEdit::load_state(ctx, id)?.cursor.char_range()?;
    Some((r.primary.index.min(r.secondary.index).into(), r.primary.index.max(r.secondary.index).into()))
}

fn document_items(app: &crate::DesignApp) -> (usize, usize) {
    let d = app.session.active().unwrap();
    (d.doc.spreads.iter().flat_map(|sp| &sp.items).count(), d.selection.items.len())
}

#[test]
fn native_select_all_selects_the_focused_fields_text() {
    // The Mac menu bar takes ⌘A before the window sees it (#30).
    let ctx = crate::test_window::context();
    let mut app = app_with_focused_field(&ctx, "frame");
    native_frame(&mut app, &ctx, vec![], Some("edit.selectAll"));
    native_frame(&mut app, &ctx, vec![], None);
    assert_eq!(field_selection(&ctx), Some((0, 5)), "the field's whole text is selected");
    assert_eq!(document_items(&app), (2, 0), "the document selection is unchanged");
}

#[test]
fn native_paste_and_copy_act_on_the_focused_field() {
    let ctx = crate::test_window::context();
    let mut app = app_with_focused_field(&ctx, "frame");
    native_frame(&mut app, &ctx, vec![], Some("edit.selectAll"));
    native_frame(&mut app, &ctx, vec![], None);
    // Copy puts the field's selected text on the clipboard.
    native_frame(&mut app, &ctx, vec![], Some("edit.copy"));
    let out = native_frame(&mut app, &ctx, vec![], None);
    assert!(out.platform_output.commands.contains(&egui::OutputCommand::CopyText("frame".into())), "{:?}", out.platform_output.commands);
    // Paste asks the integration for the clipboard, which it hands to the field as a paste.
    let out = native_frame(&mut app, &ctx, vec![], Some("edit.paste"));
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(commands.contains(&egui::ViewportCommand::RequestPaste), "{commands:?}");
    native_frame(&mut app, &ctx, vec![egui::Event::Paste("text".into())], None);
    assert_eq!(focused_text(&native_frame(&mut app, &ctx, vec![], None)).as_deref(), Some("text"));
    assert_eq!(document_items(&app), (2, 0), "nothing was pasted into the document");
}

#[test]
fn native_copy_and_paste_use_the_system_clipboard_for_canvas_text() {
    let ctx = crate::test_window::context();
    let (clip, services) = crate::test_clipboard::fake_clipboard(None, None);
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), services);
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [36, 36, 200, 200], "content": "text", "text": "hello"})).unwrap();
    let story = *app.session.active().unwrap().doc.stories.keys().next().unwrap();
    app.select_tool("type");
    app.run("text.select", json!({"story": story.0, "anchor": 0, "focus": 5})).unwrap();
    for _ in 0..3 {
        native_frame(&mut app, &ctx, vec![], None);
    }
    assert!(app.session.wants_text());

    native_frame(&mut app, &ctx, vec![], Some("edit.copy"));
    native_frame(&mut app, &ctx, vec![], None);
    assert_eq!(clip.borrow().written.last().and_then(|f| f.text.as_deref()), Some("hello"));

    let paste = native_frame(&mut app, &ctx, vec![], Some("edit.paste"));
    let commands = &paste.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(commands.contains(&egui::ViewportCommand::RequestPaste), "{commands:?}");
    native_frame(&mut app, &ctx, vec![egui::Event::Paste("world".into())], None);
    assert_eq!(app.session.active().unwrap().doc.story(story).unwrap().text, "world");
}

#[test]
fn native_undo_and_redo_act_on_the_focused_field() {
    let ctx = crate::test_window::context();
    let mut app = app_with_focused_field(&ctx, "");
    native_frame(&mut app, &ctx, vec![egui::Event::Text("abc".into())], None);
    assert_eq!(focused_text(&native_frame(&mut app, &ctx, vec![], None)).as_deref(), Some("abc"));
    native_frame(&mut app, &ctx, vec![], Some("edit.undo"));
    native_frame(&mut app, &ctx, vec![], None);
    assert_eq!(focused_text(&native_frame(&mut app, &ctx, vec![], None)).unwrap_or_default(), "", "the field's typing is undone");
    assert_eq!(document_items(&app), (2, 0), "the document's last frame is still there");
    native_frame(&mut app, &ctx, vec![], Some("edit.redo"));
    native_frame(&mut app, &ctx, vec![], None);
    assert_eq!(focused_text(&native_frame(&mut app, &ctx, vec![], None)).as_deref(), Some("abc"));
    assert_eq!(document_items(&app), (2, 0));
}

#[test]
fn native_editing_items_are_enabled_for_a_focused_field() {
    let ctx = crate::test_window::context();
    let mut app = app_with_focused_field(&ctx, "frame");
    // Nothing is selected in the document, so its Copy and Cut are off; the field's are on.
    assert!(!menu_enabled(&app, "edit.copy") && !menu_enabled(&app, "edit.cut"));
    for id in ["edit.selectAll", "edit.copy", "edit.cut", "edit.paste", "edit.undo", "edit.redo"] {
        assert!(native_menu_enabled(&app, &ctx, id), "{id}");
    }
    assert!(!native_menu_enabled(&app, &ctx, "edit.duplicate"), "other items follow the document");
    // A field in a dialog over a presentation keeps its editing items, and the menu bar's Undo goes to the field.
    app.ui.screen_mode = ScreenMode::Presentation;
    for id in ["edit.selectAll", "edit.copy", "edit.cut", "edit.paste", "edit.undo", "edit.redo"] {
        assert!(native_menu_enabled(&app, &ctx, id), "{id} in Presentation");
    }
    assert!(!native_menu_enabled(&app, &ctx, "edit.duplicate"), "the document's items stay off in Presentation");
    activate_native(&mut app, &ctx, "edit.undo", &Value::Null);
    assert!(!app.synthetic.is_empty(), "Undo is sent to the focused field in Presentation");
    app.synthetic.clear();
    app.ui.screen_mode = ScreenMode::Normal;
    app.ui.palette = None;
    native_frame(&mut app, &ctx, vec![], None);
    native_frame(&mut app, &ctx, vec![], None);
    assert!(!native_menu_enabled(&app, &ctx, "edit.copy"), "without a focused field, as the document says");
}

#[test]
fn native_select_all_without_a_focused_field_selects_the_documents_items() {
    let ctx = crate::test_window::context();
    let mut app = app_with_focused_field(&ctx, "frame");
    app.ui.palette = None;
    native_frame(&mut app, &ctx, vec![], None);
    native_frame(&mut app, &ctx, vec![], None);
    assert!(!ctx.text_edit_focused());
    native_frame(&mut app, &ctx, vec![], Some("edit.selectAll"));
    assert_eq!(document_items(&app), (2, 2));
}

#[test]
fn command_search_matches_labels_in_the_interface_language() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "de".into();
    let label = crate::i18n::tr("de", "Group");
    let items = command_search(&app, &label.to_lowercase());
    let group = items.iter().find(|i| i.id == "object.group").unwrap();
    assert_eq!(group.label, label);
    assert_eq!(group.shortcut.as_deref(), Some("Cmd+G"));
    assert!(command_search(&app, "group").iter().any(|i| i.id == "object.group"), "English labels match too");
    assert!(command_search(&app, "  ").is_empty());
    assert!(command_search(&app, "e").len() <= 14);
}

/// The app bar's search lists the file commands as the keys and the File menu run them, with those keys: Save is
/// `app.save` with ⌘S, as in Quick Apply.
#[test]
fn command_search_lists_the_file_commands_with_their_keys() {
    let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let save = command_search(&app, "save").into_iter().find(|i| i.id == "app.save").expect("Save is listed as the command its key runs");
    assert_eq!(save.shortcut.as_deref(), Some("Cmd+S"));
    assert!(!command_search(&app, "save").iter().any(|i| i.id == "file.save"), "and not again as the engine command");
}

#[test]
fn quick_apply_lists_styles_then_commands() {
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Body Copy"})).unwrap();
    let items = quick_apply_items(&s, "body", false);
    assert_eq!(items[0].id, "style.paragraph.apply");
    assert_eq!(items[0].params, json!({"name": "Body Copy"}));
    assert_eq!(items[0].kind, "Paragraph Style");
    assert!(quick_apply_items(&s, "", false).iter().all(|i| i.kind.is_empty()));
    assert!(quick_apply_items(&s, "preferences", false).iter().any(|i| i.id == "app.preferences"));
}

#[test]
fn searched_ui_commands_run_without_parameters_and_keep_preferences() {
    // Without a value these reset a setting or need a place the test host always has.
    let searched: Vec<&str> = quick_commands().map(|c| c.0).collect();
    for id in ["app.flattener", "view.screenMode", "view.zoom", "window.taskBarPin"] {
        assert!(!searched.contains(&id), "{id} is searched");
    }
    // A placed PDF: a graphic with layers.
    let mut scratch = designcraft_engine::Session::new();
    scratch.execute("file.new", &json!({})).unwrap();
    let pdf = scratch.execute("file.exportPdf", &json!({})).unwrap()["base64"].clone();
    let contexts = [
        "nothing selected",
        "text insertion point",
        "text frame selected",
        "table cell",
        "placed PDF selected",
        "text selected",
        "placed image selected",
        "book open",
    ];
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("book.dcbook");
    scratch.execute("file.saveAs", &json!({"path": dir.path().join("chapter.designcraft")})).unwrap();
    std::fs::write(&book, json!({"documents": ["chapter.designcraft"]}).to_string()).unwrap();
    // A two-page document, a saved workspace and non-default preferences, a host with window
    // controls, and file dialogs that are dismissed.
    let setup = |context: usize| {
        let services = crate::Services { clipboard_text: Some(Box::new(|| None)), ..Default::default() };
        let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));
        app.custom_titlebar = true;
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0)));
        app.run("file.new", json!({"pages": 2})).unwrap();
        app.session.prefs.recent_files.push("/nowhere/recent.dcraft".into());
        app.ui.shortcuts.insert("view.rulers", vec!["Ctrl+Alt+R".into()]);
        app.ui.hidden_menu_items.push("view.guides".into());
        app.ui.ui_scale = 1.25;
        app.ui.brightness = crate::theme::Brightness::Light;
        app.ui.task_bar_at = Some([200.0, 200.0]);
        run_ui(&mut app, "window.newWorkspace", &json!({"name": "Mine"})).unwrap().unwrap();
        match context {
            1 => {
                app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": "One", "caret": true})).unwrap();
            }
            2 => {
                let f = app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": "One"})).unwrap()["id"].clone();
                app.run("selection.set", json!({"ids": [f]})).unwrap();
            }
            3 => {
                app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
                app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
            }
            4 => {
                let f = app.run("frame.create", json!({"rect": [72, 72, 400, 400]})).unwrap()["id"].clone();
                app.run("file.place", json!({"base64": pdf, "name": "a.pdf", "frame": f})).unwrap();
                app.run("selection.set", json!({"ids": [f]})).unwrap();
            }
            // Convert Text to Table needs text selected.
            5 => {
                let f = app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": "One Two"})).unwrap();
                app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 7})).unwrap();
            }
            // Image Color Settings needs a placed raster image.
            6 => {
                let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
                let f = app.run("frame.create", json!({"rect": [72, 72, 400, 400]})).unwrap()["id"].clone();
                app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
                app.run("selection.set", json!({"ids": [f]})).unwrap();
            }
            // Preflight Book needs a book with a document.
            7 => {
                app.run("book.open", json!({"path": book})).unwrap();
            }
            _ => {}
        }
        app.ui.dialog = None;
        app
    };
    let prefs = |app: &DesignApp| {
        let u = &app.ui;
        json!({
            "shortcuts": u.shortcuts, "hiddenMenuItems": u.hidden_menu_items, "uiScale": u.ui_scale,
            "brightness": u.brightness, "workspace": u.workspace, "customWorkspaces": u.custom_workspaces,
            "docking": u.docking, "dockingHidden": u.docking_hidden, "floating": u.floating,
        })
    };
    let quick = quick_apply_items(&setup(0).session, "workspace", false);
    assert!(quick.iter().any(|i| i.id == "window.newWorkspace"));
    // Deleting needs a workspace name: the application bar's workspace menu lists them.
    assert!(!quick.iter().any(|i| i.id == "window.deleteWorkspace"));
    // Each command runs as Quick Apply runs an entry. One that needs a selection may fail
    // without it, but runs in one of the contexts; none changes a preference it wasn't asked to.
    // Opening a panel or collapsing the dock to icons changes where the panels are, as it should.
    // Edit in Story Editor opens the editor as a float-only panel of the dock, as Type › Tabs does
    // (`story_editor::follow_target`), so it changes where the panels are too.
    let opens_a_panel = [
        "app.tabsPanel",
        "app.storyEditor",
        "app.characterStylesPanel",
        "app.paragraphStylesPanel",
        "app.objectStylesPanel",
        "app.characterPanel",
        "app.paragraphPanel",
        "app.glyphsPanel",
        "app.tablePanel",
        "app.tableStylesPanel",
        "app.cellStylesPanel",
        "app.trapPresets",
        "app.preflightNow",
        "window.collapseToIcons",
    ];
    let arrangement = ["docking", "dockingHidden", "floating"];
    let mut failed = Vec::new();
    for (id, ..) in quick_commands().filter(|(id, ..)| UI_COMMANDS.iter().any(|c| c.0 == *id)) {
        let mut errors = Vec::new();
        for (i, context) in contexts.iter().enumerate() {
            let mut app = setup(i);
            let before = prefs(&app);
            match app.run(id, json!({})) {
                Err(e) => errors.push(format!("{context}: {e}")),
                Ok(_) => {
                    let after = prefs(&app);
                    let changed: Vec<&String> =
                        before.as_object().unwrap().iter().filter(|(k, v)| after.get(k.as_str()) != Some(*v)).map(|(k, _)| k).collect();
                    let changed: Vec<&String> =
                        changed.into_iter().filter(|k| !(opens_a_panel.contains(&id) && arrangement.contains(&k.as_str()))).collect();
                    if !changed.is_empty() {
                        failed.push(format!("{id} ({context}): changed {changed:?}"));
                    }
                }
            }
        }
        if errors.len() == contexts.len() {
            failed.push(format!("{id}: {errors:?}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn distribute_rows_menu_dispatches_an_undoable_edit() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    app.run("table.setRowHeight", json!({"row": 0, "height": 40, "mode": "exactly"})).unwrap();
    app.run("table.setRowHeight", json!({"row": 1, "height": 80, "mode": "exactly"})).unwrap();
    app.run("table.selectTable", json!({})).unwrap();
    activate(&mut app, "table.distributeRows", &Value::Null);
    assert!(app.ui.dialog.is_none());
    let info = app.run("table.get", json!({})).unwrap();
    assert_eq!(info["rows"][0]["height"], 60.0);
    assert_eq!(info["rows"][1]["height"], 60.0);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.run("table.get", json!({})).unwrap()["rows"][0]["height"], 40.0);
}

#[test]
fn every_menu_entry_is_a_command() {
    let mut all = Vec::new();
    for (_, items) in menu_tree() {
        walk(&items, &mut all);
    }
    assert!(all.len() > 80, "{}", all.len());
    assert!(all.iter().any(|(label, id, _)| label == "Distribute Rows Evenly" && id == "table.distributeRows"));
    for (label, id, params) in &all {
        assert!(ui_label(id).is_some() || designcraft_engine::find_command(id).is_some(), "menu entry {label}: unknown command {id}");
        assert!(!label.is_empty() && label != id, "menu entry {id} has no label");
        if let Some(o) = params.as_object() {
            assert!(!o.is_empty(), "{id}: empty fixed params");
        }
    }
    // Nested submenus parse (Type › Insert Special Character › Symbols › …).
    let ty = menu_tree().into_iter().find(|(m, _)| *m == "Type").unwrap().1;
    let special = ty.iter().find_map(|i| match i {
        Item::Sub(n, c) if n == "Insert Special Character" => Some(c.clone()),
        _ => None,
    });
    assert!(special.is_some_and(|c| c.iter().any(|i| matches!(i, Item::Sub(n, _) if n == "Symbols"))));
    // Fixed-parameter variants keep their own labels.
    assert!(all.iter().any(|(l, id, _)| l == "Fill Frame Proportionally" && id == "fit.fillFrameProportionally"));
}

#[test]
fn context_menus_hold_commands_and_menu_bar_submenus() {
    let tree = menu_tree();
    for entries in [CONTEXT_OBJECT, CONTEXT_FITTING, CONTEXT_GRAPHIC, CONTEXT_OBJECT_TAIL, CONTEXT_TEXT_FRAME, CONTEXT_TEXT, CONTEXT_CANVAS] {
        for path in entries.iter().filter_map(|e| e.strip_prefix("menu:")) {
            assert!(menu_bar_submenu(&tree, path).is_some(), "no menu bar submenu {path}");
        }
        let mut all = Vec::new();
        for (_, items) in context_parse(entries) {
            walk(&items, &mut all);
        }
        for (label, id, _) in &all {
            assert!(ui_label(id).is_some() || designcraft_engine::find_command(id).is_some(), "context entry {label}: unknown command {id}");
        }
    }
}

/// A right-click on the page opens the canvas menu at the click: the menu bar's rows with their shortcuts and check
/// marks. A row runs its command and closes the menu, after which the canvas has the keys again.
#[test]
fn a_right_click_on_the_page_opens_the_canvas_menu_and_its_rows_run() {
    use egui::{Event, Modifiers, PointerButton};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap();
    app.run("frame.create", json!({"rect": [236, 36, 400, 200]})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
    let at = h.state().app.canvas_rect.expect("the canvas").max - egui::vec2(30.0, 30.0);
    h.hover_at(at);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    assert!(crate::canvas::context_menu_open(&h.ctx), "the canvas menu is open");
    let menu = shown_rect(&h, Role::Menu, "View").expect("the canvas menu (nothing was hit), named for what it acts on");
    // Near the window's corner the menu opens up and to the left of the click: a corner of it is at the click.
    let corners = [menu.left_top(), menu.right_top(), menu.left_bottom(), menu.right_bottom()];
    assert!(corners.iter().any(|c| (*c - at).length() < 24.0), "the menu hangs at the click: {menu:?}, {at:?}");
    // Show/Hide Rulers is checked while the rulers show, and Select All shows the shortcut in effect.
    let app = &h.state().app;
    let (rulers, select_all) = (crate::i18n::tr(&app.ui.language, "Show/Hide Rulers"), crate::i18n::tr(&app.ui.language, "Select All"));
    let shortcut = shortcut_label(app, "edit.selectAll", &Value::Null);
    let rulers_on = app.ui.rulers;
    let row = {
        let checked = h.query_all_by_role_and_label(Role::MenuItemCheckBox, rulers).next().expect("the rulers' check row").accesskit_node().toggled();
        assert_eq!(checked == Some(egui::accesskit::Toggled::True), rulers_on, "{checked:?}");
        let row = h.query_all_by_role_and_label(Role::MenuItem, select_all).next().expect("the Select All row");
        assert_eq!(row.accesskit_node().data().keyboard_shortcut().map(str::to_owned), shortcut);
        row.rect()
    };
    click(&mut h, row.center());
    let doc = h.state().app.session.active().unwrap();
    assert_eq!(doc.selection.items.len(), 2, "Select All ran");
    assert!(shown_rect(&h, Role::Menu, "View").is_none(), "running a row closed the menu");
    assert!(!crate::canvas::context_menu_open(&h.ctx), "the canvas takes the keys again");
}

#[test]
fn proportional_fitting_contains_the_selected_anchored_image() {
    use designcraft_doc::ItemId;
    use designcraft_geom::Rect;

    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let host = app.run("frame.create", json!({"rect": [36, 36, 200, 200], "content": "text", "text": "Before and after."})).unwrap();
    let doc = &app.session.doc().unwrap().doc;
    let story = doc.item(ItemId(host["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    let frame = app.run("frame.create", json!({"rect": [236, 36, 256, 96]})).unwrap();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "frame": frame["id"]})).unwrap();
    app.run("object.fit", json!({"mode": "fillProportionally", "ids": [frame["id"]]})).unwrap();
    app.run("anchored.insert", json!({"ids": [frame["id"]], "story": story.0, "pos": 7})).unwrap();
    let other = app.run("frame.create", json!({"rect": [270, 36, 290, 96]})).unwrap();
    app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "frame": other["id"]})).unwrap();
    app.run("anchored.select", json!({"story": story.0, "index": 0})).unwrap();

    let object = |app: &DesignApp| app.session.doc().unwrap().doc.story(story).unwrap().objects[0].clone();
    let before = object(&app);
    let picture_bounds = |item: &designcraft_doc::Item| {
        let graphic = item.graphic().unwrap();
        graphic.xf.transform_rect_bbox(Rect::new(0.0, 0.0, graphic.size.0, graphic.size.1))
    };
    assert!(picture_bounds(&before.item).width() > before.item.inner_bounds().width());
    let page_item = |app: &DesignApp| app.session.doc().unwrap().doc.item(ItemId(other["id"].as_u64().unwrap())).unwrap().clone();
    let page_before = page_item(&app);
    app.run("object.fit", json!({"id": other["id"], "mode": "fitContentToFrame"})).unwrap();
    let page_after = page_item(&app);
    assert_ne!(page_after.content, page_before.content);
    assert_eq!(picture_bounds(&page_after), page_after.inner_bounds());
    assert_eq!(object(&app).item.content, before.item.content);
    assert!(menu_enabled(&app, "fit.contentProportionally"));
    assert!(!menu_enabled(&app, "fit.frameToContent"));
    run_ui(&mut app, "fit.contentProportionally", &json!({})).unwrap().unwrap();

    let after = object(&app);
    assert_eq!(after.item.path, before.item.path);
    assert_eq!(after.item.xf, before.item.xf);
    assert_eq!(after.position, before.position);
    let frame = after.item.inner_bounds();
    let picture = picture_bounds(&after.item);
    assert!(picture.x0 >= frame.x0 - 1e-8 && picture.x1 <= frame.x1 + 1e-8);
    assert!(picture.y0 >= frame.y0 - 1e-8 && picture.y1 <= frame.y1 + 1e-8);
    assert!((picture.width() - frame.width()).abs() < 1e-8);
    assert!((picture.width() / picture.height() - 2.0).abs() < 1e-8);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(object(&app).item.content, before.item.content);

    let layer = before.item.layer.0;
    for (flag, unavailable) in [("locked", true), ("visible", false)] {
        app.run("layer.set", json!({"id": layer, flag: unavailable})).unwrap();
        assert!(app.session.doc().unwrap().selection.anchored.is_some());
        assert!(!menu_enabled(&app, "fit.contentProportionally"));
        app.run("layer.set", json!({"id": layer, flag: !unavailable})).unwrap();
        assert!(menu_enabled(&app, "fit.contentProportionally"));
    }
}

#[test]
fn frame_context_menus_share_the_existing_fitting_submenu() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let text = app.run("frame.create", json!({"rect": [36, 36, 200, 100], "content": "text", "caret": false})).unwrap()["id"].as_u64().unwrap();
    let graphic = app.run("frame.create", json!({"rect": [236, 36, 400, 100]})).unwrap()["id"].as_u64().unwrap();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "frame": graphic})).unwrap();
    let mut expected = Vec::new();
    walk(&[menu_bar_submenu(&menu_tree(), "Object/Fitting").unwrap()], &mut expected);
    let graphic_only =
        ["fit.fillFrameProportionally", "fit.contentProportionally", "fit.contentToFrame", "fit.centerContent", "object.clearFittingOptions"];
    for (ids, has_text, has_graphic, first_is_graphic) in [
        (json!([text]), true, false, false),
        (json!([graphic]), false, true, true),
        (json!([text, graphic]), true, true, false),
        (json!([graphic, text]), true, true, true),
    ] {
        app.run("selection.set", json!({"ids": ids})).unwrap();
        let entries = context_entries(&app, ContextMenu::Object);
        assert_eq!(entries.iter().filter(|e| **e == "menu:Object/Fitting").count(), 1);
        assert_eq!(entries.contains(&"cmd:type.fillWithPlaceholder"), has_text);
        assert_eq!(entries.contains(&"cmd:object.textFrameOptions"), has_text);
        let runs = context_parse(&entries);
        let fitting: Vec<_> = runs
            .iter()
            .flat_map(|(_, items)| items)
            .filter_map(|item| if let Item::Sub(name, children) = item { (name == "Fitting").then_some(children) } else { None })
            .collect();
        assert_eq!(fitting.len(), 1);
        let fitting = fitting.first().unwrap();
        let mut commands = Vec::new();
        walk(fitting, &mut commands);
        assert_eq!(commands, expected);
        assert_eq!(commands.iter().filter(|(_, id, _)| id == "fit.frameToContent").count(), 1);
        let fit = fitting.iter().find_map(|item| match item {
            Item::Cmd { label, id, params, shortcut } if id == "fit.frameToContent" => Some((label.as_str(), params, *shortcut)),
            _ => None,
        });
        assert_eq!(fit, Some(("Fit Frame to Content", &Value::Null, Some("Cmd+Alt+C"))));
        assert_eq!(ui_label("fit.frameToContent"), Some(("Fit Frame to Content", Some("Cmd+Alt+C"))));
        assert_eq!(shortcut_of(&app, "fit.frameToContent").as_deref(), Some("Cmd+Alt+C"));
        assert!(menu_enabled(&app, "fit.frameToContent"));
        assert_eq!(menu_enabled(&app, "app.fittingOptions"), first_is_graphic);
        for id in graphic_only {
            assert_eq!(menu_enabled(&app, id), has_graphic, "{id}");
        }
    }

    app.run("selection.set", json!({"ids": [graphic, text]})).unwrap();
    let doc = std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
    doc.item_mut(designcraft_doc::ItemId(graphic)).unwrap().locked = true;
    assert!(menu_enabled(&app, "fit.frameToContent"));
    assert!(!menu_enabled(&app, "app.fittingOptions"));
    for id in graphic_only {
        assert!(!menu_enabled(&app, id), "{id}");
    }
}

#[test]
fn context_menus_without_selected_frames_have_no_frame_actions() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let check = |app: &DesignApp| {
        for kind in [ContextMenu::Object, ContextMenu::Canvas] {
            let entries = context_entries(app, kind);
            assert!(!entries.contains(&"menu:Object/Fitting"));
            assert!(!entries.contains(&"cmd:type.fillWithPlaceholder"));
            assert!(!entries.contains(&"cmd:object.textFrameOptions"));
            let mut commands = Vec::new();
            for (_, items) in context_parse(&entries) {
                walk(&items, &mut commands);
            }
            assert!(!commands.iter().any(|(_, id, _)| id == "fit.frameToContent"));
        }
    };
    check(&app); // No document.
    app.run("file.new", json!({})).unwrap();
    check(&app); // Empty selection.
    app.run("frame.create", json!({"rect": [36, 36, 200, 100], "content": "unassigned"})).unwrap();
    check(&app); // A selected shape without text or graphic content.
    app.session.doc_mut().unwrap().selection.items = vec![designcraft_doc::ItemId(u64::MAX)];
    check(&app); // A stale selection must not expose frame actions.
}

#[test]
fn the_table_menu_follows_indesigns_order() {
    // InDesign's Table menu with a text insertion point (Adobe's "How to make a table").
    let table = menu_tree().into_iter().find(|(m, _)| *m == "Table").unwrap().1;
    let labels: Vec<String> = table
        .iter()
        .map(|i| match i {
            Item::Sep => "-".to_string(),
            Item::Sub(n, _) => format!("{n} >"),
            Item::Cmd { label, .. } => label.clone(),
        })
        .collect();
    let expected = [
        "Insert Table…",
        "Create Table…",
        "Convert Text to Table…",
        "Convert Table to Text…",
        "-",
        "Table Options >",
        "Cell Options >",
        "-",
        "Insert >",
        "Delete >",
        "Select >",
        "-",
        "Merge Cells",
        "Unmerge Cells",
        "Split Cell Horizontally",
        "Split Cell Vertically",
        "Convert Cell to Graphic Cell…",
        "Convert Cell to Text Cell",
        "Convert Rows >",
        "Start Row >",
        "-",
        "Paste Before",
        "Paste After",
        "-",
        "Distribute Rows Evenly",
        "Distribute Columns Evenly",
        "Sort…",
        "-",
        "Go to Row…",
    ];
    assert_eq!(labels, expected);
    // Cmd+Alt+Shift+T opens the dialog, as InDesign's; the engine command has no shortcut of
    // its own. The Table panel is in Window › Type & Tables.
    assert_eq!(ui_label("app.insertTableDialog").and_then(|c| c.1), Some("Cmd+Alt+Shift+T"));
    assert_eq!(designcraft_engine::find_command("table.insert").unwrap().shortcut, None);
    assert_eq!(ui_label("app.tablePanel").and_then(|c| c.1), Some("Shift+F9"));
}

#[test]
fn convert_cell_to_graphic_cell_needs_a_table_target() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    assert!(!menu_enabled(&app, "app.graphicCell"), "without a table");
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    assert!(menu_enabled(&app, "app.graphicCell"), "in a table");
}

#[test]
fn the_type_menu_follows_indesigns_order() {
    // InDesign's Type menu, as Chris Nielsen opens it in "Numbering Page Sections" (2:09).
    let ty = menu_tree().into_iter().find(|(m, _)| *m == "Type").unwrap().1;
    let labels: Vec<String> = ty
        .iter()
        .map(|i| match i {
            Item::Sep => "-".to_string(),
            Item::Sub(n, _) => format!("{n} >"),
            Item::Cmd { label, .. } => label.clone(),
        })
        .collect();
    let expected = [
        "Size >",
        "-",
        "Character",
        "Paragraph",
        "Tabs",
        "Glyphs",
        "Special Characters",
        "Story",
        "-",
        "Character Styles",
        "Paragraph Styles",
        "-",
        "Create Outlines",
        "Find/Replace Font…",
        "Reload Fonts",
        "Change Case >",
        "-",
        "Type on a Path >",
        "-",
        "Notes >",
        "Track Changes >",
        "-",
        "Insert Footnote",
        "Document Footnote Options…",
        "Insert Endnote",
    ];
    assert_eq!(&labels[..expected.len()], expected, "{labels:?}");
    let pos = |l: &str| labels.iter().position(|x| x == l).unwrap_or_else(|| panic!("{l} in {labels:?}"));
    assert!(pos("Hyperlinks & Cross-References >") < pos("Text Variables >"));
    assert!(pos("Text Variables >") < pos("Bulleted & Numbered Lists >"));
    assert!(pos("Bulleted & Numbered Lists >") < pos("Insert Special Character >"));
    assert!(pos("Insert Special Character >") < pos("Insert White Space >"));
    assert!(pos("Insert Break Character >") < pos("Fill with Placeholder Text"));
    assert!(pos("Fill with Placeholder Text") < pos("Show Hidden Characters"));
    // Alignment, styles and point sizes keep their shortcuts, out of the menu as in InDesign.
    for gone in ["Align Left", "Bold", "Increase Point Size", "Paragraph Rules…"] {
        assert!(!labels.iter().any(|l| l == gone), "{gone}");
    }
    let app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let all = effective_shortcuts(&app);
    for (id, sc) in [
        ("type.alignLeft", "Cmd+Shift+L"),
        ("app.characterPanel", "Cmd+T"),
        ("app.paragraphPanel", "Cmd+Alt+T"),
        ("app.insertCurrentPageNumber", "Cmd+Alt+Shift+N"),
    ] {
        assert_eq!(all.iter().find(|(i, _)| i == id).map(|(_, s)| s.as_str()), Some(sc), "{id}");
    }
    // Markers › Current Page Number carries ⌥⇧⌘N.
    let markers = ty
        .iter()
        .find_map(|i| match i {
            Item::Sub(n, c) if n == "Insert Special Character" => {
                c.iter().find_map(|i| if let Item::Sub(n, c) = i { (n == "Markers").then(|| c.clone()) } else { None })
            }
            _ => None,
        })
        .unwrap();
    assert!(matches!(&markers[0], Item::Cmd { label, shortcut: Some("Cmd+Alt+Shift+N"), .. } if label == "Current Page Number"));
}

#[test]
fn type_panel_items_open_their_panels_and_the_marker_shortcut_inserts_a_page_number() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    activate(&mut app, "app.characterPanel", &Value::Null);
    assert!(crate::panel_docking::showing(&app, "character"));
    // Paragraph Styles opens floating, grouped with Character Styles, as in InDesign.
    activate(&mut app, "app.paragraphStylesPanel", &Value::Null);
    let layout = app.ui.docking.as_ref().unwrap();
    assert!(
        layout
            .floating
            .iter()
            .flat_map(crate::panel_docking::window_groups)
            .any(|g| g.panels == ["characterStyles", "paragraphStyles"] && g.active == 1)
    );
    let story = app.run("frame.create", json!({"rect": [36, 36, 200, 100], "content": "text", "text": "Page "})).unwrap()["story"].clone();
    app.run("text.select", json!({"story": story, "anchor": 5, "focus": 5})).unwrap();
    activate(&mut app, "app.insertCurrentPageNumber", &Value::Null);
    let d = &app.session.doc().unwrap().doc;
    assert_eq!(d.story(designcraft_doc::StoryId(story.as_u64().unwrap())).unwrap().text, "Page \u{e000}");
}

/// A key press with `modifiers` through the window's shortcut dispatch, one frame.
fn press(app: &mut crate::DesignApp, ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    let events = [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).to_vec();
    native_frame(app, ctx, events, None);
}

fn story_text(app: &crate::DesignApp, story: &Value) -> String {
    let d = &app.session.doc().unwrap().doc;
    d.story(designcraft_doc::StoryId(story.as_u64().unwrap())).unwrap().text.clone()
}

/// With the caret in a paragraph, a paragraph style's shortcut applies that style to it and types nothing.
#[test]
fn a_paragraph_style_shortcut_applies_the_style_at_the_caret() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap();
    let story = frame["story"].clone();
    app.run("style.paragraph.create", json!({"name": "Caption", "shortcut": "Cmd+Alt+Shift+9"})).unwrap();
    app.run("text.select", json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
    let style = |app: &mut crate::DesignApp| app.run("type.selectionAttrs", json!({})).unwrap()["paragraphStyle"].clone();
    assert_ne!(style(&mut app), "Caption");
    // The first frame installs the fonts and reads no keys.
    native_frame(&mut app, &ctx, Vec::new(), None);
    press(&mut app, &ctx, Key::Num9, Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(style(&mut app), "Caption", "the shortcut applied the style");
    assert_eq!(story_text(&app, &story), "ab", "the press typed nothing");
}

/// A style given a chord an app command holds doesn't take it: the press runs the command (⇧⌘F, Justify All Lines).
#[test]
fn an_app_command_chord_runs_the_command_not_the_style() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Caption", "shortcut": "Cmd+Shift+F"})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 1, "focus": 1})).unwrap();
    native_frame(&mut app, &ctx, Vec::new(), None);
    press(&mut app, &ctx, Key::F, Modifiers::COMMAND | Modifiers::SHIFT);
    let attrs = app.run("type.selectionAttrs", json!({})).unwrap();
    assert_eq!(attrs["para"]["align"], "fullyJustified", "the command ran");
    assert_ne!(attrs["paragraphStyle"], "Caption", "the style was not applied");
}

#[test]
fn type_shortcuts_insert_spaces_justify_all_lines_and_open_paragraph_rules() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap();
    let story = frame["story"].clone();
    // A selected frame and no insertion point: the spaces have nowhere to go.
    app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
    assert!(app.session.doc().unwrap().selection.text.is_none());
    assert!(!menu_enabled(&app, "app.insertEmSpace") && !menu_enabled(&app, "app.insertEnSpace"));
    press(&mut app, &ctx, Key::M, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(story_text(&app, &story), "ab");
    // Selected text: the spaces go in at an insertion point only, so the selection stays.
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 2})).unwrap();
    assert!(!menu_enabled(&app, "app.insertEmSpace") && !menu_enabled(&app, "app.insertEnSpace"));
    press(&mut app, &ctx, Key::M, Modifiers::COMMAND | Modifiers::SHIFT);
    press(&mut app, &ctx, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(story_text(&app, &story), "ab", "a selection is not replaced by a space");
    app.run("text.select", json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
    assert!(menu_enabled(&app, "app.insertEmSpace") && menu_enabled(&app, "app.insertEnSpace"));
    press(&mut app, &ctx, Key::M, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(story_text(&app, &story), "a\u{2003}b", "⇧⌘M types an em space at the caret");
    press(&mut app, &ctx, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(story_text(&app, &story), "a\u{2003}\u{2002}b", "⇧⌘N an en space after it");
    app.run("type.justify", json!({})).unwrap();
    press(&mut app, &ctx, Key::F, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["para"]["align"], "fullyJustified", "⇧⌘F justifies all lines");
    // Guard: ⌥⇧⌘J is another chord (Justification…); the rules want Shift up.
    press(&mut app, &ctx, Key::J, Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("justification"), "⌥⇧⌘J opens Justification");
    app.ui.dialog = None;
    press(&mut app, &ctx, Key::J, Modifiers::COMMAND | Modifiers::ALT);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("paragraphRules"), "⌥⌘J opens Paragraph Rules");
    // Each chord belongs to one command only, so the editor shows no conflict and nothing else fires.
    let all = effective_shortcuts(&app);
    for (sc, id) in [
        ("Cmd+Shift+F", "type.justifyAll"),
        ("Cmd+Shift+M", "app.insertEmSpace"),
        ("Cmd+Shift+N", "app.insertEnSpace"),
        ("Cmd+Alt+J", "app.paragraphRulesDialog"),
    ] {
        let owners: Vec<&str> = all.iter().filter(|(_, s)| s == sc).map(|(i, _)| i.as_str()).collect();
        assert_eq!(owners, [id], "{sc}");
    }
}

#[test]
fn insert_white_space_shows_the_em_and_en_space_shortcuts() {
    let ty = menu_tree().into_iter().find(|(m, _)| *m == "Type").unwrap().1;
    let white = ty
        .iter()
        .find_map(|i| match i {
            Item::Sub(n, c) if n == "Insert White Space" => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    // Null params, so the macOS menu bar carries the accelerator too.
    for (label, sc) in [("Em Space", "Cmd+Shift+M"), ("En Space", "Cmd+Shift+N")] {
        assert!(
            white.iter().any(|i| matches!(i, Item::Cmd { label: l, shortcut: Some(s), params, .. } if l == label && *s == sc && params.is_null())),
            "{label}"
        );
    }
}

#[test]
fn indent_to_here_types_from_its_shortcut_and_from_a_key_of_the_users_own() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let story = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap()["story"].clone();
    let here = designcraft_doc::INDENT_HERE;
    let count = |app: &DesignApp| story_text(app, &story).matches(here).count();
    // ⌘\ is Indent to Here's alone; bare \ stays the Line tool's.
    let owners: Vec<String> = effective_shortcuts(&app).into_iter().filter(|(_, s)| s == "Cmd+\\").map(|(id, _)| id).collect();
    assert_eq!(owners, ["app.insertIndentToHere"]);
    app.run("text.select", json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
    // A new context's first frame reads no keys.
    native_frame(&mut app, &ctx, vec![], None);
    press(&mut app, &ctx, Key::Backslash, Modifiers::COMMAND);
    assert_eq!(story_text(&app, &story), format!("a{here}b"), "⌘\\ types the character at the caret");
    // A key the user gives it in Keyboard Shortcuts takes over from ⌘\.
    run_ui(&mut app, "window.setShortcut", &json!({"id": "app.insertIndentToHere", "shortcut": "Cmd+Alt+Shift+9"})).unwrap().unwrap();
    press(&mut app, &ctx, Key::Backslash, Modifiers::COMMAND);
    assert_eq!(count(&app), 1, "⌘\\ no longer types it");
    press(&mut app, &ctx, Key::Num9, Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT);
    assert!(count(&app) > 1, "the user's key types it");
}

#[test]
fn native_insert_shortcuts_leave_the_document_alone_while_a_field_has_focus() {
    // On the Mac the menu bar takes ⇧⌘M before the window: with Quick Apply's field focused it
    // must not type into the story behind it.
    let ctx = crate::test_window::context();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let story = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap()["story"].clone();
    app.run("text.select", json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
    app.ui.palette = Some("x".into());
    for _ in 0..3 {
        native_frame(&mut app, &ctx, vec![], None);
    }
    assert!(ctx.text_edit_focused());
    for id in ["app.insertEmSpace", "app.insertEnSpace", "app.insertCurrentPageNumber"] {
        native_frame(&mut app, &ctx, vec![], Some(id));
        native_frame(&mut app, &ctx, vec![], None);
        assert_eq!(story_text(&app, &story), "ab", "{id}");
    }
    assert_eq!(app.ui.palette.as_deref(), Some("x"));
}

#[test]
fn native_insert_shortcuts_leave_the_document_alone_while_a_dialog_or_quick_apply_is_open() {
    // The same cases stop the window's shortcuts. In the first frame nothing has keyboard focus
    // yet, so only the open dialog or Quick Apply keeps the character out of the story.
    for open in ["", "dialog", "palette"] {
        let ctx = crate::test_window::context();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", &json!({})).unwrap();
        let story = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap()["story"].clone();
        app.run("text.select", json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
        match open {
            "dialog" => app.ui.dialog = Some(crate::dialogs::Dialog::new("paragraphRules", json!({}))),
            "palette" => app.ui.palette = Some(String::new()),
            _ => {}
        }
        native_frame(&mut app, &ctx, vec![], Some("app.insertEmSpace"));
        let want = if open.is_empty() { "a\u{2003}b" } else { "ab" };
        assert_eq!(story_text(&app, &story), want, "{open:?}");
    }
}

#[test]
fn custom_workspaces_save_apply_and_delete() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.dock_tab = "swatches".into();
    app.ui.control_bar = true;
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "Mine"})).unwrap().unwrap();
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials"})).unwrap().unwrap();
    app.ui.dock_tab = "properties".into();
    run_ui(&mut app, "window.workspace", &json!({"name": "Mine"})).unwrap().unwrap();
    assert_eq!((app.ui.dock_tab.as_str(), app.ui.control_bar, app.ui.workspace.as_str()), ("swatches", true, "Mine"));
    app.ui.dock_tab = "layers".into();
    run_ui(&mut app, "window.resetWorkspace", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.dock_tab, "swatches", "reset to the saved arrangement");
    run_ui(&mut app, "window.deleteWorkspace", &json!({"name": "Mine"})).unwrap().unwrap();
    assert!(app.ui.custom_workspaces.is_empty());
    assert_eq!(app.ui.workspace, "Essentials");
    // Essentials shows its own panels, and the deleted workspace's aren't remembered as Essentials'.
    assert_eq!(app.ui.dock_tab, "properties");
    run_ui(&mut app, "window.workspace", &json!({"name": "Book"})).unwrap().unwrap();
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials"})).unwrap().unwrap();
    assert_eq!(app.ui.dock_tab, "properties");
}

/// New Workspace › Capture (Learn Skills Daily's InDesign course, 11:40): Panel Locations and
/// Menu Customization, both on by default.
#[test]
fn new_workspace_captures_panel_locations_and_menu_customization() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    // The dialog offers both, checked.
    run_ui(&mut app, "window.newWorkspace", &json!({})).unwrap().unwrap();
    let d = app.ui.dialog.take().unwrap();
    assert_eq!(
        (d.id.as_str(), d.fields["panelLocations"].clone(), d.fields["menuCustomization"].clone()),
        ("newWorkspace", json!(true), json!(true))
    );
    // Both captured.
    app.ui.dock_tab = "swatches".into();
    app.ui.hidden_menu_items = vec!["Type/Glyphs".into()];
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "All"})).unwrap().unwrap();
    // Menus only: choosing it leaves the panels where they are.
    app.ui.hidden_menu_items = vec!["Layout/Pages".into()];
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "Menus", "panelLocations": false})).unwrap().unwrap();
    // Panels only: the menus stay as they are.
    app.ui.dock_tab = "layers".into();
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "Panels", "menuCustomization": false})).unwrap().unwrap();
    // Panel changes stay with the workspace they are made in, so these are made in Essentials.
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials"})).unwrap().unwrap();
    app.ui.dock_tab = "properties".into();
    app.ui.hidden_menu_items.clear();
    run_ui(&mut app, "window.workspace", &json!({"name": "Menus"})).unwrap().unwrap();
    assert_eq!((app.ui.dock_tab.as_str(), app.ui.hidden_menu_items.clone()), ("properties", vec!["Layout/Pages".to_string()]));
    run_ui(&mut app, "window.workspace", &json!({"name": "Panels"})).unwrap().unwrap();
    assert_eq!((app.ui.dock_tab.as_str(), app.ui.hidden_menu_items.clone()), ("layers", vec!["Layout/Pages".to_string()]));
    run_ui(&mut app, "window.workspace", &json!({"name": "All"})).unwrap().unwrap();
    assert_eq!((app.ui.dock_tab.as_str(), app.ui.hidden_menu_items.clone()), ("swatches", vec!["Type/Glyphs".to_string()]));
    // A workspace saved before the options existed restores its panels.
    let old: crate::SavedWorkspace = serde_json::from_value(json!({"name": "Old", "dockTab": "pages"})).unwrap();
    assert!(!old.keep_panels && old.hidden_menu_items.is_none());
}

/// Panel changes are saved to the workspace they are made in: choosing it again, even after a
/// restart, brings them back, and Reset brings back its defaults. Built-in and custom alike.
#[test]
fn panel_changes_stay_with_their_workspace_until_reset() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let has = |app: &crate::DesignApp, panel: &str| app.ui.docking.as_ref().is_some_and(|l| l.contains(&panel.to_string()));
    let switch = |app: &mut crate::DesignApp, name: &str| run_ui(app, "window.workspace", &json!({"name": name})).unwrap().unwrap();
    let control_bar_default = app.ui.control_bar;
    run_ui(&mut app, "window.panel", &json!({"panel": "glyphs"})).unwrap().unwrap();
    run_ui(&mut app, "window.controlBar", &json!({})).unwrap().unwrap();
    assert!(has(&app, "glyphs") && app.ui.control_bar != control_bar_default);
    switch(&mut app, "Book");
    assert!(!has(&app, "glyphs"));
    // Saved preferences keep the arrangement.
    let saved = serde_json::to_vec(&app.ui).unwrap();
    app.ui = crate::UiState::from_preferences_json(&saved).unwrap();
    switch(&mut app, "Essentials");
    assert!(has(&app, "glyphs"), "Essentials comes back as the user left it");
    assert_ne!(app.ui.control_bar, control_bar_default);
    run_ui(&mut app, "window.resetWorkspace", &json!({})).unwrap().unwrap();
    assert!(!has(&app, "glyphs"));
    assert_eq!(app.ui.control_bar, control_bar_default);
    switch(&mut app, "Book");
    switch(&mut app, "Essentials");
    assert!(!has(&app, "glyphs"), "Reset forgot the change");
    // Bars a built-in workspace doesn't choose stay as they were set while it was away.
    run_ui(&mut app, "window.panel", &json!({"panel": "glyphs"})).unwrap().unwrap();
    switch(&mut app, "Book");
    run_ui(&mut app, "window.controlBarDock", &json!({"dock": "bottom"})).unwrap().unwrap();
    switch(&mut app, "Essentials");
    assert!(has(&app, "glyphs"));
    assert_eq!(app.ui.control_bar_dock, crate::ControlBarDock::Bottom, "the remembered arrangement keeps the dock set in Book");
    // A custom workspace keeps its changes too, and Reset goes back to what it captured.
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "Mine"})).unwrap().unwrap();
    run_ui(&mut app, "window.panel", &json!({"panel": "info"})).unwrap().unwrap();
    switch(&mut app, "Essentials");
    assert!(!has(&app, "info"));
    switch(&mut app, "Mine");
    assert!(has(&app, "info"));
    run_ui(&mut app, "window.resetWorkspace", &json!({})).unwrap().unwrap();
    assert!(!has(&app, "info"));
}

#[test]
fn essentials_classic_is_the_control_panel_and_iconic_groups() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials Classic"})).unwrap().unwrap();
    assert!(app.ui.control_bar && app.ui.dock_expanded);
    let groups = app.ui.icon_groups.clone().unwrap();
    assert_eq!(groups[1], ["pages", "links", "layers"]);
    assert_eq!(groups.last().unwrap(), &["properties"]);
    assert_eq!(checked(&app, "window.workspace", &json!({"name": "Essentials Classic"})), Some(true));
    assert_eq!(checked(&app, "window.workspace", &json!({"name": "Essentials"})), Some(false));
    // Properties, Pages and Links are the open column's tabs, Layers below them.
    run_ui(&mut app, "window.panel", &json!({"panel": "pages"})).unwrap().unwrap();
    assert!(crate::panel_docking::showing(&app, "pages"));
    let layout = app.ui.docking.clone().unwrap();
    assert_eq!(crate::panel_docking::tab_group(&layout, "pages"), ["properties", "pages", "links"]);
    assert_eq!(crate::panel_docking::tab_group(&layout, "layers"), ["layers"]);
    // A workspace saved from it keeps the groups.
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "Mine"})).unwrap().unwrap();
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials"})).unwrap().unwrap();
    assert_eq!((app.ui.icon_groups.as_ref(), app.ui.dock_expanded, app.ui.control_bar), (None, true, false));
    run_ui(&mut app, "window.workspace", &json!({"name": "Mine"})).unwrap().unwrap();
    assert_eq!(app.ui.icon_groups, Some(groups));
}

#[test]
fn typography_workspace_opens_its_panels_from_named_icon_groups_and_resets() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    run_ui(&mut app, "window.workspace", &json!({"name":"Typography"})).unwrap().unwrap();
    assert!(app.ui.control_bar);
    assert!(app.ui.dock_expanded);
    assert!(app.ui.open_panel.is_none());
    let groups = app.ui.icon_groups.clone().unwrap();
    assert_eq!(groups[0], ["pages", "layers", "swatches"]);
    assert_eq!(groups[4], ["paragraph", "paragraphStyles"]);
    assert_eq!(groups[5], ["character", "characterStyles"]);
    for panel in ["pages", "paragraphStyles", "characterStyles"] {
        run_ui(&mut app, "window.panel", &json!({"panel":panel})).unwrap().unwrap();
        assert!(crate::panel_docking::showing(&app, panel), "{panel}");
        assert!(app.ui.docking.as_ref().unwrap().floating.is_empty(), "{panel} opens from its icon group");
    }
    run_ui(&mut app, "window.resetWorkspace", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.icon_groups, Some(groups));
    assert!(app.ui.open_panel.is_none());
    assert!(app.ui.dock_expanded);
    run_ui(&mut app, "window.workspace", &json!({"name":"Essentials"})).unwrap().unwrap();
    assert!(app.ui.icon_groups.is_none());
    assert!(app.ui.dock_expanded);
}

#[test]
fn the_window_menu_is_in_indesigns_order_and_reaches_every_panel() {
    let window = menu_tree().into_iter().find(|(m, _)| *m == "Window").unwrap().1;
    let names: Vec<&str> = window
        .iter()
        .filter_map(|i| match i {
            Item::Sub(n, _) => Some(n.as_str()),
            Item::Cmd { label, .. } => Some(label.as_str()),
            Item::Sep => None,
        })
        .collect();
    assert_eq!(&names[..5], ["Arrange", "Workspace", "Appearance", "Articles", "Color"]);
    let sub = |name: &str| {
        window
            .iter()
            .find_map(|i| match i {
                Item::Sub(n, c) if n == name => Some(c.clone()),
                _ => None,
            })
            .unwrap()
    };
    // Window › Workspace › Essentials Classic, Window › Color › Gradient & Swatches.
    assert!(
        sub("Workspace")
            .iter()
            .any(|i| matches!(i, Item::Cmd { id, params, .. } if id == "window.workspace" && params["name"] == "Essentials Classic"))
    );
    let color: Vec<String> = sub("Color").iter().filter_map(|i| if let Item::Cmd { label, .. } = i { Some(label.clone()) } else { None }).collect();
    assert_eq!(color, ["Color", "Gradient", "Swatches"]);
    // Every panel is in the menu.
    fn panels(items: &[Item], out: &mut Vec<String>) {
        for i in items {
            match i {
                Item::Sub(_, c) => panels(c, out),
                Item::Cmd { id, params, .. } if id == "window.panel" => out.extend(params["panel"].as_str().map(str::to_string)),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    panels(&window, &mut found);
    for (id, _, _) in crate::dock::DOCK_TABS.iter().chain(crate::dock::ICON_PANELS) {
        assert!(found.iter().any(|p| p == id), "Window menu misses the {id} panel");
    }
}

/// Every built-in workspace shows exactly the panels of its list, plus Properties: an open column of
/// Properties · Pages (· Links, where the list names it) above Layers, beside an iconic column of the
/// list's other panels in its groups (none in Essentials). The Control bar is on but in Essentials.
#[test]
fn reference_workspaces_show_exactly_their_panels() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    for (name, expected) in [
        (
            "Advanced",
            &[
                "pages",
                "links",
                "layers",
                "stroke",
                "swatches",
                "gradient",
                "objectStyles",
                "effects",
                "paragraph",
                "paragraphStyles",
                "character",
                "characterStyles",
                "table",
                "tableStyles",
                "cellStyles",
                "story",
                "dataMerge",
                "scripts",
            ][..],
        ),
        (
            "Typography",
            &[
                "pages",
                "layers",
                "swatches",
                "glyphs",
                "story",
                "hyperlinks",
                "articles",
                "scripts",
                "paragraph",
                "paragraphStyles",
                "character",
                "characterStyles",
            ],
        ),
        (
            "Book",
            &[
                "book",
                "history",
                "conditions",
                "hyperlinks",
                "bookmarks",
                "pages",
                "layers",
                "links",
                "paragraphStyles",
                "stroke",
                "swatches",
                "objectStyles",
                "textWrap",
            ],
        ),
        ("Printing and Proofing", &["history", "preflight", "links", "pages", "info", "layers", "separations", "flattener", "attributes", "effects"]),
        (
            "Interactive for PDF",
            &[
                "history",
                "pages",
                "transitions",
                "links",
                "layers",
                "color",
                "stroke",
                "gradient",
                "swatches",
                "hyperlinks",
                "bookmarks",
                "buttons",
                "media",
            ],
        ),
        ("Essentials", &["layers", "links", "properties", "pages"]),
        ("Essentials Classic", &["history", "pages", "links", "layers", "color", "stroke", "swatches", "properties"]),
        (
            "Digital Publishing",
            &["states", "buttons", "hyperlinks", "liquid", "pages", "links", "layers", "color", "stroke", "gradient", "swatches", "preflight"],
        ),
    ] {
        run_ui(&mut app, "window.workspace", &json!({"name": name})).unwrap().unwrap();
        assert_eq!(app.ui.control_bar, name != "Essentials", "{name}: the Control bar");
        assert!(app.ui.dock_expanded && app.ui.open_panel.is_none(), "{name}");
        let layout = app.ui.docking.clone().unwrap_or_else(|| crate::panel_docking::default_layout(&app.ui));
        let columns = crate::panel_docking::dock_columns(&layout);
        let names = |column: &craft_behavior::dock::Column<String>| -> Vec<Vec<String>> { column.groups.iter().map(|g| g.panels.clone()).collect() };
        let top: Vec<String> =
            ["properties", "pages", "links"].iter().filter(|p| **p != "links" || expected.contains(p)).map(|p| p.to_string()).collect();
        let open = columns.first().unwrap();
        assert!(!open.iconic);
        assert_eq!(names(open), [top, vec!["layers".to_string()]], "{name}: the open column");
        let icons: Vec<Vec<String>> = columns.get(1).map(|c| names(c)).unwrap_or_default();
        assert_eq!(columns.len(), if name == "Essentials" { 1 } else { 2 }, "{name}");
        assert!(columns.iter().skip(1).all(|c| c.iconic) && icons.iter().all(|g| !g.is_empty()), "{name}");
        // The layout holds those panels, each once, and no others.
        let mut laid_out: Vec<&str> = layout.panels().iter().map(|p| p.as_str()).filter(|p| *p != "canvas").collect();
        laid_out.sort_unstable();
        let mut want: Vec<&str> = expected.iter().copied().chain(["properties"]).collect();
        want.sort_unstable();
        want.dedup();
        assert_eq!(laid_out, want, "{name}: the layout");
        if name == "Advanced" {
            let named: Vec<Vec<&str>> = icons.iter().map(|g| g.iter().map(String::as_str).collect()).collect();
            assert_eq!(
                named,
                [
                    &["stroke", "swatches", "gradient"][..],
                    &["objectStyles", "effects"],
                    &["paragraph", "paragraphStyles"],
                    &["character", "characterStyles"],
                    &["table", "tableStyles", "cellStyles"],
                    &["story"],
                    &["dataMerge", "scripts"],
                ],
                "the owner's Advanced: the groups without the open column's panels"
            );
        }
    }
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials"})).unwrap().unwrap();
    assert_eq!(app.ui.open_panel, None);
}

#[test]
fn hide_and_show_menu_items() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let items = all_menu_items();
    let (menu, label) = items.iter().find(|(m, _)| m == "Edit").cloned().expect("Edit items");
    let key = menu_key(&menu, &label);
    run_ui(&mut app, "window.hideMenuItem", &json!({"item": key})).unwrap().unwrap();
    assert!(app.ui.hidden_menu_items.contains(&key));
    run_ui(&mut app, "window.hideMenuItem", &json!({"item": key, "hidden": false})).unwrap().unwrap();
    assert!(app.ui.hidden_menu_items.is_empty());
    assert!(items.len() > 100, "every menu's items are listed: {}", items.len());
    let mut unique = items.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), items.len(), "each (menu, label) is listed once, so Edit › Menus has one row per key");
}

/// The Type menu as drawn: the name of every row it shows.
fn drawn_type_menu(app: &mut DesignApp) -> Vec<String> {
    let ty = menu_tree().into_iter().find(|(m, _)| *m == "Type").unwrap().1;
    let h = open_menu(app, vec![("Type", ty)], egui::vec2(400.0, 4000.0));
    shown_rows(&h)
}

/// Tate-Chu-Yoko, Ruby, Kenten and Warichu are in the Type menu of InDesign's Japanese edition
/// only: they show while Show CJK Features is on, which follows the interface language until
/// the user sets it. Hidden, they still run.
#[test]
fn cjk_menu_items_follow_show_cjk_features() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let ty = menu_tree().into_iter().find(|(m, _)| *m == "Type").unwrap().1;
    let cjk: Vec<String> = ty
        .iter()
        .filter_map(|i| match i {
            Item::Cmd { label, id, .. } if CJK_ONLY.contains(&id.as_str()) => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(cjk.len(), 4, "{cjk:?}");
    let drawn = |app: &mut DesignApp| {
        let labels = drawn_type_menu(app);
        assert!(labels.iter().any(|l| l == crate::i18n::tr(&app.ui.language, "Story Direction")), "in both editions: {labels:?}");
        let shown: Vec<bool> = cjk.iter().map(|l| labels.iter().any(|d| d == crate::i18n::tr(&app.ui.language, l))).collect();
        assert!(shown.iter().all(|s| *s == shown[0]), "{shown:?}");
        shown[0]
    };
    for (lang, on) in [("", false), ("de", false), ("ja", true), ("zh", true), ("ko", true)] {
        app.ui.language = lang.into();
        assert_eq!(crate::cjk_features(&app), on, "{lang}");
        assert_eq!(drawn(&mut app), on, "{lang}");
    }
    app.run("prefs.set", json!({"cjkFeatures": false})).unwrap();
    assert!(!drawn(&mut app), "off in a Korean interface");
    app.ui.language = String::new();
    app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
    assert!(drawn(&mut app), "on in an English interface");
    assert!(quick_apply_items(&app.session, "ruby", crate::cjk_features(&app)).iter().any(|i| i.id == "app.rubyDialog"));
    app.run("prefs.set", json!({"cjkFeatures": false})).unwrap();
    assert!(!drawn(&mut app));
    assert!(!quick_apply_items(&app.session, "ruby", crate::cjk_features(&app)).iter().any(|i| i.id == "app.rubyDialog"));
    app.run("app.rubyDialog", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("ruby"), "hidden, not removed");
}

/// The CJK commands sit in a group of their own, after a separator, and hiding them leaves no
/// separator at the end of the menu.
#[test]
fn cjk_menu_items_have_their_own_group() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ty = menu_tree().into_iter().find(|(m, _)| *m == "Type").unwrap().1;
    let first = ty.iter().position(|i| matches!(i, Item::Cmd { id, .. } if CJK_ONLY.contains(&id.as_str()))).unwrap();
    assert!(matches!(ty[first - 1], Item::Sep), "separator before the CJK group");
    assert!(matches!(ty[first - 2], Item::Sub(..)), "the group comes after Story Direction");
    app.ui.language = String::new();
    app.run("prefs.set", json!({"cjkFeatures": false})).unwrap();
    assert!(!has_shown_item(&app, &ty[first..]), "nothing left after the separator");
    app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
    assert!(has_shown_item(&app, &ty[first..]));
}

/// Preferences › Type › Show CJK Features: left as it is, it keeps following the interface
/// language; changed, it is kept in prefs.json.
#[test]
fn show_cjk_features_is_a_persisted_preference() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "ja".into();
    run_ui(&mut app, "app.preferences", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["cjkFeatures"], true);
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.session.prefs.cjk_features, None, "untouched: follows the language");
    run_ui(&mut app, "app.preferences", &json!({})).unwrap().unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("cjkFeatures".into(), json!(false));
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.session.prefs.cjk_features, Some(false));
    assert!(!crate::cjk_features(&app));
    // prefs.json round trip; a file from before the setting follows the language.
    let saved = serde_json::to_vec(&app.session.prefs).unwrap();
    assert_eq!(serde_json::from_slice::<designcraft_engine::Prefs>(&saved).unwrap().cjk_features, Some(false));
    assert_eq!(serde_json::from_str::<designcraft_engine::Prefs>(r#"{"scaleStrokes": false}"#).unwrap().cjk_features, None);
    assert_eq!(app.run("prefs.set", json!({"cjkFeatures": null})).unwrap()["cjkFeatures"], Value::Null);
    assert!(crate::cjk_features(&app), "follows the Japanese interface again");
}

/// Preferences › Type › Show Right-to-Left Features: off in an English interface and on in an
/// Arabic one until it is changed; changed, it is kept in prefs.json, and null follows the
/// interface language again.
#[test]
fn show_rtl_features_is_a_persisted_preference() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    for (lang, on) in [("", false), ("de", false), ("ja", false), ("ar", true)] {
        app.ui.language = lang.into();
        assert_eq!(crate::rtl_features(&app), on, "{lang:?}");
    }
    app.ui.language = String::new();
    run_ui(&mut app, "app.preferences", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["rtlFeatures"], false);
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.session.prefs.rtl_features, None, "untouched: follows the language");
    run_ui(&mut app, "app.preferences", &json!({})).unwrap().unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("rtlFeatures".into(), json!(true));
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.session.prefs.rtl_features, Some(true));
    assert!(crate::rtl_features(&app), "on in an English interface");
    // prefs.json round trip; a file from before the setting follows the language.
    let saved = serde_json::to_vec(&app.session.prefs).unwrap();
    assert_eq!(serde_json::from_slice::<designcraft_engine::Prefs>(&saved).unwrap().rtl_features, Some(true));
    assert_eq!(serde_json::from_str::<designcraft_engine::Prefs>(r#"{"scaleStrokes": false}"#).unwrap().rtl_features, None);
    assert_eq!(app.run("prefs.set", json!({"rtlFeatures": null})).unwrap()["rtlFeatures"], Value::Null);
    assert!(!crate::rtl_features(&app), "follows the English interface again");
}

#[test]
fn menu_button_fits_its_anchor_and_resets_scroll_on_reopen() {
    // Workspace/panel menus may be in the middle; the status-bar zoom menu opens upwards.
    for anchor_y in [0.0, 130.0, 260.0] {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let mut tick = 0;
        let mut frame = |events: Vec<egui::Event>| {
            tick += 1;
            let mut button = None;
            let mut first = None;
            let mut last = None;
            let mut output =
                ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(tick as f64 / 60.0), events, ..Default::default() }, |ui| {
                    ui.add_space(anchor_y);
                    let response = menu_button(ui, "Long menu", |ui| {
                        for i in 0..60 {
                            let response = ui.button(format!("Item {i}"));
                            if i == 0 {
                                first = Some((response.rect, ui.clip_rect()));
                            }
                            if i == 59 {
                                last = Some((response.rect, ui.clip_rect()));
                            }
                        }
                    });
                    button = Some(response.response);
                });
            output.textures_delta.clear();
            (button.expect("menu button"), first, last)
        };
        let click =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(vec![]);
        let (button, _, _) = frame(vec![]);
        let anchor = button.rect;
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(anchor.center()), click(anchor.center(), pressed)]);
        }
        for _ in 0..3 {
            frame(vec![]);
        }
        let popup = ctx.memory(|memory| memory.area_rect(egui::Popup::default_response_id(&button))).expect("open menu");
        assert!(screen.contains_rect(popup), "menu at {anchor_y} fits in the viewport: {popup:?}");
        assert!(
            popup.top() >= anchor.bottom() - 1.0 || popup.bottom() <= anchor.top() + 1.0,
            "menu at {anchor_y} stays on one side of its button: {popup:?}, {anchor:?}"
        );
        let (_, first, last) = frame(vec![]);
        let (first, clip) = first.expect("first row");
        assert!(clip.contains_rect(first), "newly opened menu starts at the first row");
        assert!(!clip.intersects(last.expect("last row").0), "last row starts below the scroll area");

        frame(vec![
            egui::Event::PointerMoved(popup.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -5000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        for _ in 0..60 {
            frame(vec![]);
        }
        let (_, first, last) = frame(vec![]);
        let (last, clip) = last.expect("scrolled last row");
        assert!(popup.contains_rect(last) && clip.contains_rect(last), "last row is reachable: {last:?}, {popup:?}, {clip:?}");
        assert!(!clip.intersects(first.expect("scrolled first row").0), "menu really scrolled away from its start");

        let outside = egui::pos2(screen.right() - 10.0, screen.center().y);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(outside), click(outside, pressed)]);
        }
        assert!(!egui::Popup::is_any_open(&ctx), "outside click closes the menu");
        assert!(frame(vec![]).1.is_none(), "closed menu is no longer drawn");
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(anchor.center()), click(anchor.center(), pressed)]);
        }
        for _ in 0..3 {
            frame(vec![]);
        }
        let (_, first, last) = frame(vec![]);
        let (first, clip) = first.expect("reopened first row");
        assert!(popup.contains_rect(first) && clip.contains_rect(first), "reopening resets to the first row: {first:?}, {clip:?}");
        assert!(!clip.intersects(last.expect("reopened last row").0), "reopening discards the old scroll offset");
    }
}

#[test]
fn tiny_menu_viewport_does_not_force_the_default_scroll_height() {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 100.0));
    let mut tick = 0;
    let mut frame = |events: Vec<egui::Event>| {
        tick += 1;
        let mut button = None;
        let mut output =
            ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(tick as f64 / 60.0), events, ..Default::default() }, |ui| {
                ui.add_space(35.0);
                let response = menu_button(ui, "Long menu", |ui| {
                    for i in 0..20 {
                        let _ = ui.button(format!("Item {i}"));
                    }
                });
                button = Some(response.response);
            });
        output.textures_delta.clear();
        button.expect("menu button")
    };
    frame(vec![]);
    let button = frame(vec![]);
    let pos = button.rect.center();
    for pressed in [true, false] {
        frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ]);
    }
    for _ in 0..3 {
        frame(vec![]);
    }
    let popup = ctx.memory(|memory| memory.area_rect(egui::Popup::default_response_id(&button))).expect("open menu");
    let space = (screen.bottom() - button.rect.bottom()).max(button.rect.top() - screen.top());
    assert!(space < 64.0, "fixture has less space than egui's default minimum scroll height");
    // A complete command row may not fit, but the scroll area's minimum must not make
    // the popup exceed its height budget or cover the button that dismisses it.
    assert!(popup.height() <= space, "tiny menu respects its available height: {popup:?}, {space}");
    assert!(screen.contains_rect(popup), "tiny menu remains inside the viewport: {popup:?}");
    assert!(
        popup.top() >= button.rect.bottom() - 1.0 || popup.bottom() <= button.rect.top() + 1.0,
        "tiny menu stays beside its anchor: {popup:?}, {:?}",
        button.rect
    );
}

#[test]
fn clipped_submenu_does_not_open_when_hovering_outside_menu() {
    // `menu_button`'s submenus inside an egui menu (the panels' menus that are still egui): the menu bar's own submenus
    // are framework rows now, so the egui submenu row is `menu_button` itself, as `menu_items` drew it.
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0));
    let mut tick = 0;
    let mut frame = |spacing: f32, events: Vec<egui::Event>| {
        tick += 1;
        let mut button_rect = egui::Rect::NOTHING;
        let mut hidden_submenu = None;
        let mut output =
            ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(tick as f64 / 60.0), events, ..Default::default() }, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    let response = ui.menu_button("Menu", |ui| {
                        egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                            ui.add_space(spacing);
                            let button_id = ui.next_auto_id();
                            menu_button(ui, "Hidden submenu", |ui| {
                                let _ = ui.button("Preferences…");
                            });
                            let response = ui.ctx().read_response(button_id).expect("submenu button response");
                            let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item.is_some());
                            hidden_submenu = Some((response.rect, ui.clip_rect(), open));
                        });
                    });
                    button_rect = response.response.rect;
                });
            });
        output.textures_delta.clear();
        (button_rect, hidden_submenu)
    };
    frame(500.0, vec![]);
    let button = frame(500.0, vec![]).0.center();
    for pressed in [true, false] {
        frame(
            500.0,
            vec![
                egui::Event::PointerMoved(button),
                egui::Event::PointerButton { pos: button, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ],
        );
    }
    for _ in 0..3 {
        frame(500.0, vec![]);
    }
    let (_, Some((hidden, clip, open))) = frame(500.0, vec![]) else { panic!("test menu is open") };
    assert!(!open, "submenu starts closed");
    assert!(screen.contains_rect(hidden), "hidden row remains inside the screen: {hidden:?}");
    assert!(!clip.intersects(hidden), "submenu must be fully clipped: {hidden:?}, {clip:?}");
    let (_, Some((_, _, open))) = frame(500.0, vec![egui::Event::PointerMoved(hidden.center())]) else { panic!("test menu remains open") };
    assert!(!open, "hovering the clipped row's position outside the menu must not open its submenu");

    let partial_spacing = 500.0 - (hidden.top() - clip.bottom()) - 6.0;
    let (_, Some((partial, clip, open))) = frame(partial_spacing, vec![]) else { panic!("test menu remains open") };
    assert!(!open);
    assert!(partial.top() < clip.bottom() && partial.bottom() > clip.bottom(), "row must be partially clipped: {partial:?}, {clip:?}");
    let outside = egui::pos2(partial.center().x, clip.bottom() + 1.0);
    let (_, Some((_, _, open))) = frame(partial_spacing, vec![egui::Event::PointerMoved(outside)]) else { panic!("test menu remains open") };
    assert!(!open, "hovering the clipped portion of a partially visible row must not open its submenu");
    let visible = partial.intersect(clip).center();
    let (_, Some((_, _, open))) = frame(partial_spacing, vec![egui::Event::PointerMoved(visible)]) else { panic!("test menu remains open") };
    assert!(open, "hovering the visible portion still opens the submenu");
    let (_, Some((_, _, open))) = frame(500.0, vec![]) else { panic!("test menu remains open") };
    assert!(!open, "an open submenu closes when its row becomes fully clipped");
}

#[test]
fn native_labels_keep_their_ampersands() {
    assert_eq!(native_label("Numbering & Section Options…"), "Numbering && Section Options…");
    assert_eq!(native_label("A&&B"), "A&&&&B");
    assert_eq!(native_label("Pages"), "Pages");
}

#[test]
fn the_mac_window_menu_minimizes_with_cmd_m() {
    let window = native_menu_tree().into_iter().find(|(t, _)| *t == "Window").map(|(_, e)| e).unwrap_or_default();
    assert!(matches!(window.first(), Some(Item::Cmd { id, shortcut: Some("Cmd+M"), .. }) if id == "window.minimize"), "{:?}", window.first());
    assert!(matches!(window.get(1), Some(Item::Sep)));
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(run_ui(&mut app, "window.minimize", &Value::Null).is_some_and(|r| r.is_err()), "no host window controls");
    app.native_menu = true;
    assert!(menu_enabled(&app, "window.minimize") && !menu_enabled(&app, "window.maximize"));
    run_ui(&mut app, "window.minimize", &Value::Null).unwrap().unwrap();
    assert_eq!(app.pending_window_commands, [egui::ViewportCommand::Minimized(true)]);
}

#[test]
fn mac_settings_follow_about_in_the_app_menu_and_leave_edit() {
    let pos = |command: &str| MAC_APP_MENU.iter().position(|m| matches!(m, AppMenuItem::Cmd { command: c, .. } if *c == command));
    let (Some(about), Some(settings)) = (pos("help.about"), pos("app.preferences")) else { panic!("About and Settings are in the app menu") };
    assert!(about < settings);
    assert_eq!(MAC_APP_MENU.get(settings - 1), Some(&AppMenuItem::Sep));
    // Language and Appearance follow Settings, as in the suite's other apps, titled in the interface language.
    assert_eq!(MAC_APP_MENU.get(settings + 1), Some(&AppMenuItem::Language));
    assert_eq!(MAC_APP_MENU.get(settings + 2), Some(&AppMenuItem::Appearance));
    assert_eq!(MAC_APP_MENU.get(settings + 3), Some(&AppMenuItem::Sep));
    let label = |command: &str| {
        MAC_APP_MENU.iter().find_map(|m| match m {
            AppMenuItem::Cmd { label, command: c, .. } if *c == command => Some(*label),
            _ => None,
        })
    };
    assert_eq!(label("app.preferences"), Some("Settings…"));
    let ids = MAC_APP_MENU.iter().filter_map(|m| if let AppMenuItem::Cmd { id, .. } = m { Some(*id) } else { None }).collect::<Vec<_>>();
    assert!(ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id)), "native ids are unique: {ids:?}");

    let edit = |tree: Vec<(&'static str, Vec<Item>)>| {
        let mut out = Vec::new();
        walk(&tree.into_iter().find(|(t, _)| *t == "Edit").map(|(_, e)| e).unwrap_or_default(), &mut out);
        out.into_iter().map(|(_, id, _)| id).collect::<Vec<_>>()
    };
    assert!(edit(menu_tree()).iter().any(|id| id == "app.preferences"), "the in-window Edit menu keeps Preferences");
    let native = native_menu_tree();
    let mut all = Vec::new();
    for (_, entries) in &native {
        walk(entries, &mut all);
    }
    assert!(!all.iter().any(|(_, id, _)| id == "app.preferences"), "the macOS menu bar has Settings only in the app menu");
    assert!(edit(native_menu_tree()).iter().any(|id| id == "app.keyboardShortcuts"));
    for (title, entries) in &native {
        assert!(!matches!(entries.first(), Some(Item::Sep)) && !matches!(entries.last(), Some(Item::Sep)), "{title}: separator at an end");
        assert!(entries.windows(2).all(|w| !matches!(w, [Item::Sep, Item::Sep])), "{title}: doubled separator");
    }
}

#[test]
fn appearance_moves_from_window_to_the_mac_app_menu() {
    let window = |tree: Vec<(&'static str, Vec<Item>)>| tree.into_iter().find(|(t, _)| *t == "Window").map(|(_, e)| e).unwrap_or_default();
    assert!(window(menu_tree()).iter().any(|e| matches!(e, Item::Sub(name, _) if name == APPEARANCE)), "Window › Appearance in the window");
    let mut native = Vec::new();
    for (_, entries) in native_menu_tree() {
        walk(&entries, &mut native);
    }
    assert!(!native.iter().any(|(_, id, _)| id == "window.theme"), "the macOS menu bar has the theme rows only in the app menu");
    assert!(!window(native_menu_tree()).iter().any(|e| matches!(e, Item::Sub(name, _) if name == APPEARANCE)));
    assert!(MAC_APP_MENU.contains(&AppMenuItem::Appearance));
}

#[test]
fn an_appearance_row_shows_its_theme_in_its_mode_and_takes_the_check() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let top = appearance_items();
    // The theme rows sit in the Light Theme and Dark Theme submenus.
    fn flat(items: &[Item], out: &mut Vec<Item>) {
        for it in items {
            match it {
                Item::Sub(_, children) => flat(children, out),
                it => out.push(it.clone()),
            }
        }
    }
    let mut rows = Vec::new();
    flat(&top, &mut rows);
    assert!(top.iter().any(|it| matches!(it, Item::Sub(_, children) if !children.is_empty())), "the themes are in submenus");
    let checked_rows = |app: &crate::DesignApp| {
        rows.iter()
            .filter_map(|r| match r {
                Item::Cmd { id, params, .. } if checked(app, id, params) == Some(true) => Some(params.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let mode_checked =
        |app: &crate::DesignApp| checked_rows(app).into_iter().filter(|p| p.get("theme").is_none()).map(|p| p["mode"].clone()).collect::<Vec<_>>();
    app.run("window.appearanceMode", json!({"mode": "light"})).expect("light mode");
    let light = app.appearance.look().theme.clone();
    assert_eq!(mode_checked(&app), [json!("light")], "the Light radio is checked");
    for slot in ["light", "dark"] {
        let in_slot = checked_rows(&app).into_iter().filter(|p| p["slot"] == slot).count();
        assert_eq!(in_slot, 1, "one {slot} theme is checked: {:?}", checked_rows(&app));
    }

    let params = rows
        .iter()
        .find_map(|r| match r {
            Item::Cmd { id, params, .. } if id == "window.theme" && params["mode"] == "dark" && params["theme"] != light.as_str() => {
                Some(params.clone())
            }
            _ => None,
        })
        .expect("a dark row for another theme");
    assert_eq!(params["scope"], "app", "a menu pick is DesignCraft's own");
    let suite = app.appearance.client().accepted().suite.clone();
    app.run("window.theme", params.clone()).expect("the row runs");
    let look = app.appearance.look().clone();
    assert_eq!(Some(look.theme.as_str()), params["theme"].as_str(), "the row's theme shows");
    assert_eq!(look.mode, craft_theme::Mode::Dark, "in the row's mode");
    assert!(checked_rows(&app).contains(&params), "the check follows the pick");
    assert_eq!(mode_checked(&app), [json!("dark")]);
    assert_eq!(app.appearance.client().accepted().suite, suite, "the suite's choice is left alone");

    let (toggle, toggle_params) = match rows.last() {
        Some(Item::Cmd { id, params, .. }) => (id.clone(), params.clone()),
        other => panic!("the mode toggle is last: {other:?}"),
    };
    assert_eq!(checked(&app, &toggle, &toggle_params), None, "the toggle is a plain row");
    app.run(&toggle, toggle_params).expect("the toggle runs");
    assert_eq!(app.appearance.look().mode, craft_theme::Mode::Light, "the toggle shows the other mode");

    let sync = match rows.first() {
        Some(Item::Cmd { id, params, .. }) => (id.clone(), params.clone()),
        other => panic!("Sync with System is first: {other:?}"),
    };
    app.run(&sync.0, sync.1.clone()).expect("Sync with System runs");
    assert_eq!(mode_checked(&app), [json!("system")], "only Sync with System is checked of the modes");
}

/// Web save: a download that couldn't start is an error and leaves the document unsaved; one
/// that started marks it saved.
#[test]
fn web_save_marks_the_document_saved_only_after_the_download_starts() {
    let dir = tempfile::tempdir().unwrap();
    // The title names a temporary path: on native, file.saveAs writes where the web build doesn't.
    let title = dir.path().join("doc").to_string_lossy().to_string();
    let fails = std::rc::Rc::new(std::cell::Cell::new(true));
    let f = fails.clone();
    let services = crate::Services {
        download: Some(Box::new(move |_: &str, _: &[u8]| if f.get() { Err("blocked".into()) } else { Ok(()) })),
        ..Default::default()
    };
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({"title": title})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 300, 200]})).unwrap();
    assert!(app.session.active().unwrap().is_dirty());

    let e = app.run("app.save", json!({})).unwrap_err();
    assert!(e.contains("blocked"), "{e}");
    assert!(app.session.active().unwrap().is_dirty(), "a failed download leaves the document unsaved");

    fails.set(false);
    app.run("app.save", json!({})).unwrap();
    assert!(!app.session.active().unwrap().is_dirty());
}

/// The names of the start screen's buttons (its cards among them), as its AccessKit tree names them.
fn start_screen_buttons(app: &mut crate::DesignApp) -> Vec<String> {
    let ctx = crate::test_window::context();
    crate::theme::install_fonts(&ctx, "");
    ctx.enable_accesskit();
    let mut names = Vec::new();
    for _ in 0..3 {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
        if let Some(update) = out.platform_output.accesskit_update.take() {
            let buttons = update.nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::Button);
            names = buttons.filter_map(|(_, node)| node.label().map(str::to_owned)).collect();
        }
    }
    names
}

fn start_screen_texts(app: &mut crate::DesignApp) -> Vec<String> {
    let ctx = crate::test_window::context();
    crate::theme::install_fonts(&ctx, "");
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

/// File › Open Recent: the files first (`app.openRecent {index}`), then Clear Recent Files.
#[test]
fn open_recent_lists_the_files_then_clear() {
    let tree = menu_tree();
    let file = &tree.iter().find(|(m, _)| *m == "File").unwrap().1;
    let Some(Item::Sub(name, children)) = file.get(2) else { panic!("Open Recent after Open…: {:?}", file.get(2)) };
    assert_eq!(format!("File/{name}"), OPEN_RECENT);
    assert!(matches!(children.as_slice(), [Item::Cmd { id, .. }] if id == "file.clearRecent"));
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(recent_items(&app).is_empty());
    assert!(!menu_enabled(&app, "file.clearRecent"));
    app.session.prefs.note_recent_file("/work/a.designcraft");
    app.session.prefs.note_recent_file("/work/b.idml");
    let items = recent_items(&app);
    let labels: Vec<_> = items
        .iter()
        .map(|i| match i {
            Item::Cmd { label, id, params, .. } => format!("{label} {id} {params}"),
            Item::Sep => "-".into(),
            Item::Sub(..) => "sub".into(),
        })
        .collect();
    assert_eq!(labels, ["b.idml app.openRecent {\"index\":0}", "a.designcraft app.openRecent {\"index\":1}", "-"]);
    assert!(menu_enabled(&app, "file.clearRecent"));
    assert!(menu_enabled(&app, "app.openRecent"));
}

/// A recent file that is gone says so in an alert (and the start screen still lists it).
#[test]
fn open_recent_of_a_missing_file_alerts_and_the_start_screen_lists_recent_files() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(!start_screen_texts(&mut app).iter().any(|t| t == "Recent files"), "no section without recent files");
    app.session.prefs.note_recent_file("/nonexistent/dc-recent/gone.designcraft");
    assert!(app.run("app.openRecent", json!({"index": 0})).is_err());
    let d = app.ui.dialog.take().expect("an alert");
    assert_eq!(d.fields["title"], "Can't Open the File");
    assert_eq!(d.fields["file"], "gone.designcraft");
    assert!(d.fields["message"].as_str().unwrap().contains("can't be found"));
    assert!(app.run("app.openRecent", json!({"index": 9})).is_err(), "out of range: an error, not a panic");
    app.ui.dialog = None;
    let texts = start_screen_texts(&mut app);
    assert!(texts.iter().any(|t| t == "Recent files"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "gone"), "the card names it without `.designcraft`: {texts:?}");
}

/// On a short window (1366 x 768 laptops) the start screen is taller than the window; the part
/// below the fold has to be reachable by scrolling instead of being cut off.
#[test]
fn start_screen_scrolls_when_the_window_is_too_short() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    crate::theme::install_fonts(&ctx, "");
    let size = egui::vec2(1366.0, 300.0);
    let mut tile_y = |events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
        out.shapes.iter().find_map(|s| match &s.shape {
            // The preset tiles paint their names even when scrolled out of view (labels skip that).
            egui::Shape::Text(t) if t.galley.text() == "Tabloid" => Some(t.pos.y),
            _ => None,
        })
    };
    let at = egui::pos2(600.0, 150.0);
    let mut before = None;
    for _ in 0..3 {
        before = tile_y(vec![egui::Event::PointerMoved(at)]);
    }
    let before = before.expect("the Tabloid tile is laid out");
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
    };
    let mut after = tile_y(vec![egui::Event::PointerMoved(at), wheel]);
    for _ in 0..30 {
        after = tile_y(Vec::new());
    }
    let after = after.expect("the Tabloid tile is laid out");
    assert!(after < before - 50.0, "the start screen should scroll: {before} -> {after}");
}

// Regression test for #329: on the start screen (no document) the Help menu's links were greyed out.
#[test]
fn help_links_are_enabled_without_a_document() {
    let app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(app.session.active().is_none());
    let ids: Vec<&str> = UI_COMMANDS.iter().map(|c| c.0).filter(|id| id.starts_with("help.")).collect();
    assert!(ids.contains(&"help.discord") && ids.contains(&"help.github"), "{ids:?}");
    for id in ids {
        assert!(menu_enabled(&app, id), "{id} must work from the start screen");
    }
    assert!(!menu_enabled(&app, "view.rulers"), "other UI commands still need a document");
}

// Regression test for #248: the start screen offered no A6 sheet (it listed only the first ten presets).
#[test]
fn start_screen_offers_every_print_preset_including_a6() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    // The cards by their accessible names: a stacked card paints a name of more than ten characters as two lines
    // ("Letter" over "- Half"), so the painted text runs no longer hold whole names.
    let texts = start_screen_buttons(&mut app);
    for p in designcraft_doc::build::PRESETS.iter().filter(|p| p.intent == designcraft_doc::Intent::Print) {
        assert!(texts.iter().any(|t| t == p.name), "start screen lacks the {} card: {texts:?}", p.name);
    }
    assert!(texts.iter().any(|t| t == "A6"), "{texts:?}");
    let a6 = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A6").unwrap();
    assert!((a6.width - 105.0 * 72.0 / 25.4).abs() < 0.01 && (a6.height - 148.0 * 72.0 / 25.4).abs() < 0.01, "{a6:?}");
    let page = crate::panels::properties::PAGE_PRESETS.iter().find(|p| p.0 == "A6").expect("Properties page-size list has A6");
    assert!((page.1 - a6.width).abs() < 0.01 && (page.2 - a6.height).abs() < 0.01, "{page:?} vs {a6:?}");
}

// Regression test for #249: a menu row only reacted over its text, not across the whole row.
#[test]
fn menu_rows_are_selectable_across_the_full_width() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    // A longer row beside Preferences… makes the menu wider than Preferences…'s own label.
    let entries = vec![cmd_item("app.preferences", Value::Null), cmd_item("app.exportBatch", Value::Null)];
    let mut h = open_menu(&mut app, vec![("Test", entries)], egui::vec2(600.0, 400.0));
    let row = shown_rect(&h, Role::MenuItem, "Preferences…").expect("the Preferences… row");
    let other = shown_rect(&h, Role::MenuItem, "Export Layouts and Versions…").expect("the longer row");
    assert!((row.width() - other.width()).abs() < 0.5, "the rows share the menu's width: {row:?}, {other:?}");
    click(&mut h, egui::pos2(row.right() - 6.0, row.center().y));
    drop(h);
    assert!(app.ui.dialog.is_some(), "clicking the empty end of the Preferences… row must choose it");
}

/// Quick Apply and the menu search list no unavailable docking command and no label twice
/// among the UI commands.
#[test]
fn searched_ui_commands_are_available_and_named_once() {
    let ui_ids: Vec<&str> = UI_COMMANDS.iter().map(|c| c.0).collect();
    let searched: Vec<(&str, &str)> = quick_commands().filter(|c| ui_ids.contains(&c.0)).map(|c| (c.0, c.1)).collect();
    assert!(!searched.iter().any(|c| matches!(c.0, "window.panel.window" | "window.workspace.lock" | "window.workspace")), "{searched:?}");
    assert!(searched.iter().any(|c| c.0 == "window.collapseToIcons"), "Collapse to Icons is searched");
    // Quick Apply runs an entry as `app.run(id, {})`, so each docking command it lists must
    // work without params.
    let docking = |id: &str| {
        id.starts_with("window.panel")
            || id.starts_with("window.workspace")
            || id.starts_with("ui.dock")
            || matches!(id, "window.floatPanel" | "window.dockPanel" | "window.collapseToIcons" | "window.resetWorkspace")
    };
    let failing: Vec<(&str, String)> = searched
        .iter()
        .filter(|c| docking(c.0))
        .filter_map(|c| {
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run(c.0, json!({})).err().map(|e| (c.0, e))
        })
        .collect();
    assert!(failing.is_empty(), "searched docking commands that fail with {{}}: {failing:?}");
    let mut labels: Vec<&str> = searched.iter().map(|c| c.1).collect();
    labels.sort_unstable();
    let before = labels.len();
    labels.dedup();
    assert_eq!(labels.len(), before, "a label twice: {searched:?}");
}

/// Keys a floating panel's own OS window left over run the main window's tool shortcuts,
/// Escape and the active tool's keys.
#[test]
fn forwarded_keys_run_shortcuts() {
    use egui::{Event, Key, Modifiers};
    fn press(key: Key) -> Vec<Event> {
        [true, false].map(|pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE }).to_vec()
    }
    let ctx = egui::Context::default();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let frame = app.session.execute("frame.create", &json!({"rect": [36, 36, 200, 200]})).unwrap();
    app.session.execute("selection.set", &json!({"ids": [frame["id"]]})).unwrap();
    forwarded_shortcuts(&mut app, &ctx, press(Key::P), Modifiers::NONE);
    assert_ne!(app.session.tool_id(), "selection", "P picks a tool");
    forwarded_shortcuts(&mut app, &ctx, press(Key::Escape), Modifiers::NONE);
    assert_eq!(app.session.tool_id(), "selection", "Escape goes back to the Selection tool");
    app.session.execute("selection.set", &json!({"ids": [frame["id"]]})).unwrap();
    forwarded_shortcuts(&mut app, &ctx, press(Key::Delete), Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.item(designcraft_doc::ItemId(frame["id"].as_u64().unwrap())).is_none(), "Delete clears the selection");
}

#[test]
fn powerpoint_export_embeds_fonts_only_when_asked() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    let written = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = written.clone();
    app.services.write = Some(Box::new(move |_, bytes: &[u8]| {
        sink.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }));
    // The menu's own call has no params: no embedding, as in PowerPoint's save, and the engine's
    // "fonts are not embedded" warning reaches the caller.
    let r = run_ui(&mut app, "app.exportPptx", &json!({"path": "/tmp/default.pptx"})).unwrap().unwrap();
    let warned =
        |r: &Value| r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("fonts are not embedded"))));
    assert!(warned(&r), "the default export says the fonts are not embedded: {r}");
    let presentation = |bytes: &[u8]| {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut z.by_name("ppt/presentation.xml").unwrap(), &mut xml).unwrap();
        xml
    };
    let default_pres = presentation(written.lock().unwrap().as_slice());
    assert!(!default_pres.contains("<p:embeddedFontLst>") && !default_pres.contains("embedTrueTypeFonts=\"1\""), "{default_pres}");
    written.lock().unwrap().clear();
    // Asking for embedding writes the faces as parts of the presentation.
    let r = run_ui(&mut app, "app.exportPptx", &json!({"path": "/tmp/asked.pptx", "embedFonts": true})).unwrap().unwrap();
    assert!(!warned(&r), "nothing is left to say about the fonts: {r}");
    let asked_pres = presentation(written.lock().unwrap().as_slice());
    assert!(asked_pres.contains("embedTrueTypeFonts=\"1\"") && asked_pres.contains("<p:embeddedFontLst>"), "{asked_pres}");
    assert!(!written.lock().unwrap().is_empty(), "the file is still written");
}

#[test]
fn exports_show_their_warnings_as_imports_do() {
    // Scripts read `warnings` from the result; someone exporting from the menus sees them in the
    // status line and an alert, or not at all.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.services.write = Some(Box::new(|_, _| Ok(())));
    run_ui(&mut app, "app.exportPdf", &json!({"path": "/tmp/fits.pdf"})).unwrap().unwrap();
    assert!(app.ui.dialog.is_none() && app.ui.status.is_empty(), "nothing to say: {}", app.ui.status);
    let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries a notice that must not vanish from the export without a warning.";
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 56], "content": "text", "text": text})).unwrap();
    app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
    app.run("object.opacity", json!({"opacity": 1.0, "blend": "multiply"})).unwrap();
    for (cmd, file, says) in [("app.exportPdf", "overset.pdf", "do not fit"), ("app.exportPptx", "blend.pptx", "blend modes")] {
        app.ui.dialog = None;
        app.status("");
        let r = run_ui(&mut app, cmd, &json!({"path": format!("/tmp/{file}")})).unwrap().unwrap();
        let alert = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("{cmd} shows its warnings: {r}"));
        assert_eq!((alert.id.as_str(), alert.s("title").as_str(), alert.s("file").as_str()), ("alert", "Export Warnings", file));
        assert!(alert.s("message").contains(says), "{cmd}: {}", alert.s("message"));
        assert!(app.ui.status.starts_with(file) && app.ui.status.contains(says), "{cmd}: {}", app.ui.status);
    }
}

#[test]
fn idml_export_shows_its_warnings() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    // IDML is written by the engine itself, so these are real files.
    let dir = tempfile::tempdir().unwrap();
    let r = run_ui(&mut app, "app.exportIdml", &json!({"path": dir.path().join("clean.idml").to_string_lossy()})).unwrap().unwrap();
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert!(app.ui.dialog.is_none(), "nothing to say");
    app.run("hyphenation.addException", json!({"word": "Zu~ckerkuchen"})).unwrap();
    let r = run_ui(&mut app, "app.exportIdml", &json!({"path": dir.path().join("words.idml").to_string_lossy()})).unwrap().unwrap();
    let alert = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("the warnings are shown: {r}"));
    assert_eq!((alert.id.as_str(), alert.s("title").as_str(), alert.s("file").as_str()), ("alert", "Export Warnings", "words.idml"));
    assert!(alert.s("message").contains("hyphenation exception"), "{}", alert.s("message"));
    assert!(app.ui.status.starts_with("words.idml"), "{}", app.ui.status);
}

#[test]
fn export_results_carry_an_empty_warnings_list_when_nothing_is_reported() {
    // The engine's export contract keeps `warnings` present and empty; a caller can then tell
    // "nothing to report" from "this command has no such field" without a second lookup.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.services.write = Some(Box::new(|_, _| Ok(())));
    let r = run_ui(&mut app, "app.exportXml", &json!({"path": "/tmp/no-warnings.xml"})).unwrap().unwrap();
    assert_eq!(r["warnings"], json!([]), "an empty list, not a missing key: {r}");
}

#[test]
fn powerpoint_export_keeps_the_warnings_for_the_caller() {
    // `file.exportPptx` reports warnings (objects drawn without their blend mode, effects
    // PowerPoint has no objects for); the UI command writes the file itself, so it must pass
    // them on rather than drop them.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200]})).unwrap();
    app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
    app.run("object.opacity", json!({"opacity": 1.0, "blend": "multiply"})).unwrap();
    let written = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = written.clone();
    app.services.write = Some(Box::new(move |_, bytes: &[u8]| {
        sink.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }));
    let r = run_ui(&mut app, "app.exportPptx", &json!({"path": "/tmp/warnings.pptx"})).unwrap().unwrap();
    let warnings = r["warnings"].as_array().expect("the engine's warnings reach the caller");
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("blend modes"))), "the blend-mode warning is kept: {r}");
    assert!(!written.lock().unwrap().is_empty(), "the file is still written");
}

#[test]
fn document_window_place_and_exports_show_omitted_nested_svg_warnings() {
    let b64 = |bytes: &[u8]| designcraft_engine::cmd::base64_encode(bytes);
    let clean = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="blue"/></svg>"#;
    let broken = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="10" height="10" href="data:image/svg+xml;base64,{}"/></svg>"#,
        b64(b"<svg xmlns='http://www.w3.org/2000/svg'><unclosed")
    );
    let expected = "bad.svg: left out SVG images inside the placed SVG that are damaged or, together, too large";

    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.services.write = Some(Box::new(|_, _| Ok(())));

    // Placing a clean SVG produces no alert.
    app.open_file("file.place", json!({"base64": b64(clean.as_bytes()), "name": "clean.svg", "x": 10, "y": 10})).unwrap();
    assert!(app.ui.dialog.is_none(), "clean SVG must not open an alert");

    // Placing an SVG with a damaged nested SVG opens Import Warnings in the document window.
    app.open_file("file.place", json!({"base64": b64(broken.as_bytes()), "name": "bad.svg", "x": 40, "y": 40, "width": 60})).unwrap();
    let alert = app.ui.dialog.as_ref().expect("placing an SVG with omitted nested SVGs must show Import Warnings");
    assert_eq!((alert.id.as_str(), alert.s("title").as_str()), ("alert", "Import Warnings"));
    assert!(alert.s("message").contains(expected), "{}", alert.s("message"));
    assert!(app.ui.status.contains(expected), "{}", app.ui.status);

    // Multi-file place.load with empty file name must not prefix status with ": ".
    app.ui.dialog = None;
    app.status("");
    app.open_named_file("place.load", json!({"files": [{"base64": b64(broken.as_bytes()), "name": "bad.svg"}]}), String::new()).unwrap();
    assert!(!app.ui.status.starts_with(':'), "status must not have a leading colon: {}", app.ui.status);
    assert!(app.ui.status.contains(expected), "{}", app.ui.status);

    // Export Page as PNG (app.exportPng) and Export PowerPoint (app.exportPptx) show Export Warnings.
    for (cmd, file) in [("app.exportPng", "page.png"), ("app.exportPptx", "deck.pptx")] {
        app.ui.dialog = None;
        app.status("");
        let r = run_ui(&mut app, cmd, &json!({"path": format!("/tmp/{file}")})).unwrap().unwrap();
        let alert = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("{cmd} must show Export Warnings: {r}"));
        assert_eq!((alert.id.as_str(), alert.s("title").as_str(), alert.s("file").as_str()), ("alert", "Export Warnings", file));
        assert!(alert.s("message").contains(expected), "{cmd}: {}", alert.s("message"));
        assert!(app.ui.status.starts_with(file) && app.ui.status.contains(expected), "{cmd}: {}", app.ui.status);
    }

    // Export Images (PNG and JPEG) shows Export Warnings too.
    let dir = tempfile::tempdir().unwrap();
    for (format, file) in [("png", "out.png"), ("jpeg", "out.jpg")] {
        app.ui.dialog = None;
        app.status("");
        let path = dir.path().join(file).to_string_lossy().into_owned();
        let r = run_ui(&mut app, "app.exportImages", &json!({"path": path, "format": format, "ppi": 72})).unwrap().unwrap();
        let alert = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("app.exportImages ({format}) must show Export Warnings: {r}"));
        assert_eq!((alert.id.as_str(), alert.s("title").as_str(), alert.s("file").as_str()), ("alert", "Export Warnings", file));
        assert!(alert.s("message").contains(expected), "{format}: {}", alert.s("message"));
    }

    // Relinking an affected SVG surfaces Import Warnings without duplicating its file name.
    let relink_path = dir.path().join("bad.svg");
    std::fs::write(&relink_path, &broken).unwrap();
    let aid = app.session.active().unwrap().doc.assets.values().find(|a| a.name == "bad.svg").unwrap().id;
    let relinked = app.run("links.relink", json!({"asset": aid.0, "path": relink_path.to_string_lossy()})).unwrap();
    app.ui.dialog = None;
    app.status("");
    crate::dialogs::relink_forms::relink_status(&mut app, &relinked);
    let alert = app.ui.dialog.as_ref().expect("relink_status must show Import Warnings");
    assert_eq!((alert.id.as_str(), alert.s("title").as_str()), ("alert", "Import Warnings"));
    assert_eq!(alert.s("message"), expected);
    assert_eq!(app.ui.status, expected, "status must not double-prefix the file name");

    // Find Missing Links (relink_found) surfaces Import Warnings for relinked SVGs too.
    let moved_dir = dir.path().join("moved");
    std::fs::create_dir_all(&moved_dir).unwrap();
    let moved_path = moved_dir.join("bad.svg");
    std::fs::rename(&relink_path, &moved_path).unwrap();
    app.ui.dialog = None;
    app.status("");
    let search = designcraft_engine::cmd::MissingSearch { found: vec![(aid, moved_path)], not_found: Vec::new(), truncated: false };
    app.relink_found(&search, &egui::Context::default(), &None);
    let alert = app.ui.dialog.as_ref().expect("relink_found must show Import Warnings");
    assert_eq!((alert.id.as_str(), alert.s("title").as_str()), ("alert", "Import Warnings"));
    assert_eq!(alert.s("message"), expected);
    assert_eq!(app.ui.status, expected);
}

#[test]
fn file_menu_ends_with_quit_but_the_macos_menu_bar_leaves_it_to_the_app_menu() {
    let file = |tree: Vec<(&'static str, Vec<Item>)>| {
        let mut out = Vec::new();
        walk(&tree.into_iter().find(|(t, _)| *t == "File").map(|(_, e)| e).unwrap_or_default(), &mut out);
        out.into_iter().map(|(_, id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!(file(menu_tree()).last().map(String::as_str), Some("app.quit"), "File ends with the quit item");
    assert!(!file(native_menu_tree()).iter().any(|id| id == "app.quit"), "macOS has Quit only in the app menu");
    let native = native_menu_tree();
    let file_items = native.iter().find(|(t, _)| *t == "File").map(|(_, e)| e);
    assert!(!matches!(file_items.and_then(|e| e.last()), Some(Item::Sep)), "no separator left at the end of File");
}

#[test]
fn zoom_commands_zoom_around_the_pointer_when_it_is_over_the_canvas() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    let frame = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let rect = app.canvas_rect.unwrap();
    let pointer = rect.center() + egui::vec2(200.0, 120.0);
    let under = |app: &crate::DesignApp, at: egui::Pos2| crate::canvas::Xf::new(app.canvas_rect.unwrap(), app.view().unwrap()).to_canvas(at);
    let before = under(&app, pointer);
    let zoom = app.view().unwrap().zoom;

    // The command with a pointer position keeps the point under it fixed.
    app.run("view.zoomIn", json!({"at": [pointer.x, pointer.y]})).unwrap();
    assert!(app.view().unwrap().zoom > zoom);
    let after = under(&app, pointer);
    assert!((after.x - before.x).abs() < 1e-3 && (after.y - before.y).abs() < 1e-3);
    app.run("view.zoomOut", json!({"at": [pointer.x, pointer.y]})).unwrap();
    let after = under(&app, pointer);
    assert!((after.x - before.x).abs() < 1e-3 && (after.y - before.y).abs() < 1e-3);

    // A position outside the canvas (or none: the menu) zooms around the centre.
    let centre = under(&app, rect.center());
    app.run("view.zoomIn", json!({"at": [-50.0, -50.0]})).unwrap();
    let kept = under(&app, rect.center());
    assert!((kept.x - centre.x).abs() < 1e-3 && (kept.y - centre.y).abs() < 1e-3);
    app.run("view.zoomIn", json!({})).unwrap();
    let kept = under(&app, rect.center());
    assert!((kept.x - centre.x).abs() < 1e-3 && (kept.y - centre.y).abs() < 1e-3);

    // The keyboard shortcut uses the pointer.
    app.run("view.zoom", json!({"zoom": 1.0})).unwrap();
    let before = under(&app, pointer);
    frame(&mut app, vec![egui::Event::PointerMoved(pointer)]);
    let key = egui::Event::Key { key: egui::Key::Equals, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    frame(&mut app, vec![key]);
    assert!(app.view().unwrap().zoom > 1.0);
    let after = under(&app, pointer);
    assert!((after.x - before.x).abs() < 1e-3 && (after.y - before.y).abs() < 1e-3);

    // The native menu bar's key equivalent (macOS) leaves the pointer in the window and uses it.
    app.run("view.zoom", json!({"zoom": 1.0})).unwrap();
    let before = under(&app, pointer);
    native_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(pointer)], Some("view.zoomIn"));
    assert!(app.view().unwrap().zoom > 1.0);
    let after = under(&app, pointer);
    assert!((after.x - before.x).abs() < 1e-3 && (after.y - before.y).abs() < 1e-3);
    // A click in the menu bar takes the pointer out of the window: the centre stays. The canvas's centre as it is
    // now: the window's layout can settle after the first two frames `rect` was read in, and the canvas then has
    // another size (its top left, which the points under the pointer above depend on, stays).
    let mid = app.canvas_rect.unwrap().center();
    let centre = under(&app, mid);
    native_frame(&mut app, &ctx, vec![egui::Event::PointerGone], Some("view.zoomOut"));
    let kept = under(&app, mid);
    assert!((kept.x - centre.x).abs() < 1e-3 && (kept.y - centre.y).abs() < 1e-3);
}

#[test]
fn window_menu_commands_restore_hidden_panels() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let ctx = crate::test_window::context();
    ctx.enable_accesskit();
    // The labels of the tabs the last pass drew, as the AccessKit tree names them.
    let tabs = std::cell::RefCell::new(Vec::<String>::new());
    let frame = |app: &mut crate::DesignApp| {
        for _ in 0..2 {
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            });
            if let Some(update) = out.platform_output.accesskit_update.take() {
                let labels = update.nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::Tab);
                *tabs.borrow_mut() = labels.filter_map(|(_, node)| node.label().map(str::to_owned)).collect();
            }
            out.textures_delta.clear();
        }
    };
    let props_tab = || tabs.borrow().iter().any(|label| label == "Properties");
    frame(&mut app);
    assert!(props_tab(), "properties panel starts visible");

    // Window › Properties unhides panels hidden by Tab.
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 1);
    frame(&mut app);
    assert!(!props_tab());
    run_ui(&mut app, "window.panel", &json!({"panel": "properties"})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    frame(&mut app);
    assert!(props_tab(), "Window > Properties restores hidden panels");

    // Shift+Tab + Type/Window panel commands unhide and reveal the requested panel.
    run_ui(&mut app, "window.hidePanelsExceptTools", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 2);
    run_ui(&mut app, "app.characterPanel", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(crate::panel_docking::showing(&app, "character"));

    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    run_ui(&mut app, "app.paragraphStylesPanel", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(crate::panel_docking::showing(&app, "paragraphStyles"));

    // Float-only Tabs: opening when hidden reveals it; choosing it while already open but hidden
    // reveals it instead of closing it invisibly.
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    run_ui(&mut app, "window.panel", &json!({"panel": "tabs"})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(crate::panel_docking::floating_panels(&app).iter().any(|p| p == "tabs"));

    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    run_ui(&mut app, "window.panel", &json!({"panel": "tabs"})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(crate::panel_docking::floating_panels(&app).iter().any(|p| p == "tabs"), "Tabs stays open when unhidden");

    // Table toggle activates instead of closing while hidden.
    run_ui(&mut app, "window.panel", &json!({"panel": "table"})).unwrap().unwrap();
    assert!(crate::panel_docking::showing(&app, "table"));
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    run_ui(&mut app, "app.tablePanel", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(crate::panel_docking::showing(&app, "table"));

    // An open flyout in an iconic column isn't closed by Window › <panel> while hidden.
    run_ui(&mut app, "window.workspace", &json!({"name": "Typography"})).unwrap().unwrap();
    run_ui(&mut app, "window.panel", &json!({"panel": "character"})).unwrap().unwrap();
    assert_eq!(app.ui.docking_flyout.as_deref(), Some("character"));
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    run_ui(&mut app, "window.panel", &json!({"panel": "character"})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(crate::panel_docking::showing(&app, "character"));

    // Window › Workspace › Reset and Control restore hidden panels.
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials"})).unwrap().unwrap();
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    run_ui(&mut app, "window.resetWorkspace", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    frame(&mut app);
    assert!(props_tab(), "Reset Workspace restores hidden panels");

    app.ui.control_bar = true;
    run_ui(&mut app, "window.hidePanels", &json!({})).unwrap().unwrap();
    assert_eq!(checked(&app, "window.controlBar", &Value::Null), Some(false));
    run_ui(&mut app, "window.controlBar", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.hidden_panels, 0);
    assert!(app.ui.control_bar);
    assert_eq!(checked(&app, "window.controlBar", &Value::Null), Some(true));
}

/// Type ▸ Insert Math Expression… with an equation selected edits that equation (#2559): the
/// dialog starts with its LaTeX and size, and OK replaces it in place instead of adding another.
#[test]
fn insert_math_expression_edits_the_selected_equation() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("math.insert", json!({"latex": r"\frac{a}{b}", "size": 24, "x": 100, "y": 100})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    let count = |app: &crate::DesignApp| app.session.active().unwrap().doc.all_items().len();
    let before = count(&app);
    activate(&mut app, "math.insert", &Value::Null);
    let d = app.ui.dialog.as_mut().expect("the dialog opens");
    assert_eq!(d.id, "cmd:math.insert");
    assert_eq!(d.s("latex"), r"\frac{a}{b}", "it starts with the equation's LaTeX");
    assert_eq!(d.s("size"), "24", "and its size");
    d.fields.insert("latex".into(), json!(r"\sqrt{x}"));
    // Through the real dialog, then OK.
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    out.textures_delta.clear();
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == "cmd:math.insert"), "the dialog is still open");
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(count(&app), before, "no second equation");
    let doc = &app.session.active().unwrap().doc;
    let it = doc.item(id).unwrap();
    assert_eq!(it.alt_text, r"\sqrt{x}");
    let (_, (_, h24)) = designcraft_engine::math::to_svg(r"\sqrt{x}", 24.0);
    assert!((it.graphic().unwrap().size.1 - h24).abs() < 1e-6, "the size is kept");
}

/// With anything but an equation selected, the menu item still inserts a new equation.
#[test]
fn insert_math_expression_inserts_beside_other_selections() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 200, 200]})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    activate(&mut app, "math.insert", &Value::Null);
    let d = app.ui.dialog.as_ref().expect("the dialog opens");
    assert!(d.fields.get("id").is_none() && d.s("latex").is_empty());
}

#[test]
fn the_object_styles_command_opens_the_object_styles_panel() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    run_ui(&mut app, "app.objectStylesPanel", &json!({})).unwrap().unwrap();
    assert!(crate::panel_docking::showing(&app, "objectStyles"));
}

#[test]
fn control_bar_dock_command_workspaces_preferences_and_control_channel() {
    use crate::ControlBarDock;
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Top);
    assert_eq!(checked(&app, "window.controlBarDock", &Value::Null), Some(false));
    assert_eq!(checked(&app, "window.controlBarDock", &json!({"dock": "top"})), Some(true));
    assert_eq!(checked(&app, "window.controlBarDock", &json!({"dock": "bottom"})), Some(false));

    // Toggle, explicit top/bottom, and invalid value rejection.
    assert_eq!(run_ui(&mut app, "window.controlBarDock", &json!({})).unwrap().unwrap(), json!("bottom"));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);
    assert_eq!(checked(&app, "window.controlBarDock", &Value::Null), Some(true));
    assert_eq!(checked(&app, "window.controlBarDock", &json!({"dock": "bottom"})), Some(true));
    assert!(run_ui(&mut app, "window.controlBarDock", &json!({"dock": "left"})).unwrap().is_err());
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);
    assert_eq!(run_ui(&mut app, "window.controlBarDock", &json!({"dock": "top"})).unwrap().unwrap(), json!("top"));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Top);

    // Custom workspaces capture/restore/reset control_bar_dock, while panelLocations: false and built-in workspaces preserve the user's choice.
    app.ui.control_bar = true;
    app.ui.control_bar_dock = ControlBarDock::Bottom;
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "BottomDock"})).unwrap().unwrap();
    run_ui(&mut app, "window.workspace", &json!({"name": "Essentials Classic"})).unwrap().unwrap();
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom, "built-in workspaces preserve the user's dock position");
    app.ui.control_bar_dock = ControlBarDock::Top;
    run_ui(&mut app, "window.newWorkspace", &json!({"name": "MenusOnly", "panelLocations": false})).unwrap().unwrap();
    app.ui.control_bar_dock = ControlBarDock::Bottom;
    run_ui(&mut app, "window.workspace", &json!({"name": "MenusOnly"})).unwrap().unwrap();
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom, "panelLocations: false leaves dock position alone");
    app.ui.control_bar_dock = ControlBarDock::Top;
    run_ui(&mut app, "window.workspace", &json!({"name": "BottomDock"})).unwrap().unwrap();
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);
    app.ui.control_bar_dock = ControlBarDock::Top;
    run_ui(&mut app, "window.resetWorkspace", &json!({})).unwrap().unwrap();
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);

    // Saved JSON backward compatibility: missing field defaults to Top; Bottom round-trips.
    let old_ui: crate::UiState = serde_json::from_str("{}").unwrap();
    assert_eq!(old_ui.control_bar_dock, ControlBarDock::Top);
    let old_ws: crate::SavedWorkspace = serde_json::from_value(json!({"name": "Legacy"})).unwrap();
    assert_eq!(old_ws.control_bar_dock, ControlBarDock::Top);
    let saved_json = serde_json::to_value(&app.ui).unwrap();
    let roundtrip: crate::UiState = serde_json::from_value(saved_json).unwrap();
    assert_eq!(roundtrip.control_bar_dock, ControlBarDock::Bottom);

    // Control channel: ui.set {controlBarDock} and ui.inspect.
    let ctx = egui::Context::default();
    let call = |app: &mut crate::DesignApp, method: &str, params: Value| {
        let (req, _) = crate::control::ControlRequest::new(method, params);
        match crate::control::handle(app, &ctx, &req) {
            crate::control::Outcome::Done(v) => v,
            crate::control::Outcome::Screenshot { .. } => panic!("unexpected screenshot"),
        }
    };
    assert_eq!(call(&mut app, "ui.set", json!({"controlBarDock": "top"}))["ok"], json!(true));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Top);
    assert_eq!(call(&mut app, "ui.set", json!({"controlBarDock": "bottom"}))["ok"], json!(true));
    assert_eq!(call(&mut app, "ui.inspect", json!({}))["result"]["ui"]["controlBarDock"], json!("bottom"));
    assert_eq!(call(&mut app, "ui.set", json!({"controlBarDock": "side"}))["ok"], json!(false));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);
}

#[test]
fn ui_set_preserves_control_bar_dock_error_when_combined_with_close_panel() {
    use crate::ControlBarDock;
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = egui::Context::default();
    let call = |app: &mut crate::DesignApp, params: Value| {
        let (req, _) = crate::control::ControlRequest::new("ui.set", params);
        match crate::control::handle(app, &ctx, &req) {
            crate::control::Outcome::Done(v) => v,
            crate::control::Outcome::Screenshot { .. } => panic!("unexpected screenshot"),
        }
    };

    assert_eq!(call(&mut app, json!({"controlBarDock": "bottom", "panel": "properties"}))["ok"], json!(true));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);
    assert_eq!(app.ui.docking_opened.as_deref(), Some("properties"));

    // An invalid controlBarDock fails the combined request: closePanel, which still applies, doesn't turn it into ok:true.
    assert_eq!(call(&mut app, json!({"controlBarDock": "left", "closePanel": true}))["ok"], json!(false));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Bottom);
    assert!(app.ui.docking_opened.is_none());

    // A valid combined request updates the dock and closes the opened panel.
    call(&mut app, json!({"panel": "properties"}));
    assert_eq!(app.ui.docking_opened.as_deref(), Some("properties"));
    assert_eq!(call(&mut app, json!({"controlBarDock": "top", "closePanel": true}))["ok"], json!(true));
    assert_eq!(app.ui.control_bar_dock, ControlBarDock::Top);
    assert!(app.ui.docking_opened.is_none());
}

/// The y of the text that reads `label` in Quick Apply's rows, which all start at `row_x` (`label_x` of a row): the same
/// text elsewhere in the window (a panel showing the selection's style) starts elsewhere.
fn row_y(shapes: &[egui::epaint::ClippedShape], label: &str, row_x: f32) -> Option<f32> {
    shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == label && (t.pos.x - row_x).abs() < 0.5 && s.clip_rect.contains(t.pos) => Some(t.pos.y),
        _ => None,
    })
}

/// Quick Apply lists what was picked last above the other rows of an empty query, keeps it in the saved preferences,
/// lists only the kinds the user leaves on, and gives every row its kind's icon.
#[test]
fn quick_apply_lists_recent_picks_first_and_only_the_kinds_it_is_told() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    app.session.execute("frame.create", &json!({"rect": [36, 36, 136, 136], "content": "unassigned"})).unwrap();
    app.session.execute("style.object.create", &json!({"name": "Magenta Box"})).unwrap();
    app.session.execute("style.table.create", &json!({"name": "Grid Table"})).unwrap();
    let ctx = crate::test_window::context();
    let frames = |app: &mut crate::DesignApp, n: usize| {
        let mut shapes = Vec::new();
        for _ in 0..n {
            shapes = quick_apply_frame(app, &ctx, vec![]).shapes;
        }
        shapes
    };
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };

    // Every kind is listed, each row with an icon.
    let all = palette_entries(&app, &QuickType::ALL);
    assert!(all.iter().any(|e| e.command() == &style_command("style.table.apply", "Grid Table")), "table styles are listed");
    assert!(all.iter().all(|e| e.icon().is_some()), "every row shows its kind's icon");

    // An empty query lists commands only; the style needs a query.
    app.ui.palette = Some(String::new());
    let shapes = frames(&mut app, 3);
    let first_command = quick_apply_items(&app.session, "", false).first().map(|it| crate::i18n::tr(&app.ui.language, &it.label).to_owned()).unwrap();
    let row_x = label_x(&shapes, &first_command).expect("the first suggested command");
    assert!(row_y(&shapes, "Magenta Box", row_x).is_none());

    // Pick the style.
    quick_apply_frame(&mut app, &ctx, vec![egui::Event::Text("magenta".into())]);
    quick_apply_frame(&mut app, &ctx, vec![]);
    quick_apply_frame(&mut app, &ctx, vec![enter(true), enter(false)]);
    quick_apply_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.ui.palette, None, "picking closes Quick Apply");
    assert_eq!(app.ui.quick_apply_recent.first(), Some(&style_command("style.object.apply", "Magenta Box").id));

    // The saved preferences keep it, and the next empty query lists it above the commands.
    let saved = serde_json::to_vec(&app.ui).unwrap();
    app.ui = crate::UiState::from_preferences_json(&saved).unwrap();
    app.ui.palette = Some(String::new());
    let shapes = frames(&mut app, 3);
    let recent_y = row_y(&shapes, "Magenta Box", row_x).expect("the style picked last is listed on an empty query");
    let command_y = row_y(&shapes, &first_command, row_x).expect("the commands follow");
    assert!(recent_y < command_y, "the recent pick ({recent_y}) is above the commands ({command_y})");
    app.ui.palette = None;
    frames(&mut app, 1);

    // Leave object styles out: a query that matches the style no longer lists it, nor does the empty query.
    let r = app.run("window.quickApplyTypes", json!({"type": "objectStyles", "on": false})).unwrap();
    assert!(!r["types"].as_array().unwrap().iter().any(|t| t == "objectStyles"));
    assert!(palette_entries(&app, &shown_types(&app.ui)).iter().all(|e| e.command() != &style_command("style.object.apply", "Magenta Box")));
    app.ui.palette = Some(String::new());
    let shapes = frames(&mut app, 3);
    // The search field's hint names the kinds listed, which can widen the box: its rows start elsewhere.
    let row_x = label_x(&shapes, &first_command).expect("the commands are still listed");
    assert!(row_y(&shapes, "Magenta Box", row_x).is_none(), "a left-out kind's recent pick is not listed");
    assert_eq!(checked(&app, "window.quickApplyTypes", &json!({"type": "objectStyles"})), Some(false));
    assert_eq!(checked(&app, "window.quickApplyTypes", &json!({"type": "tableStyles"})), Some(true));
    // A pick the app refuses (a table style with no table selected) says why and isn't kept as recent.
    let recent = app.ui.quick_apply_recent.clone();
    app.ui.status.clear();
    app.ui.palette = Some(String::new());
    frames(&mut app, 3);
    quick_apply_frame(&mut app, &ctx, vec![egui::Event::Text("grid table".into())]);
    quick_apply_frame(&mut app, &ctx, vec![]);
    quick_apply_frame(&mut app, &ctx, vec![enter(true), enter(false)]);
    quick_apply_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.ui.palette, None, "picking closes Quick Apply");
    assert_eq!(app.ui.quick_apply_recent, recent, "the refused table style is not kept");
    assert!(!app.ui.status.is_empty(), "the status bar says why nothing happened");
    // Quick Apply always lists something: the command and Preferences' OK refuse to leave every kind out, and
    // Preferences stays open without applying anything.
    assert!(app.run("window.quickApplyTypes", json!({"types": []})).is_err());
    app.run("app.preferences", json!({})).unwrap();
    let scale = app.ui.ui_scale;
    let d = app.ui.dialog.as_mut().expect("Preferences");
    for kind in QuickType::ALL {
        d.fields.insert(format!("quickApply.{}", kind.key()), json!(false));
    }
    d.fields.insert("uiScale".into(), json!(150.0));
    assert!(crate::dialogs::confirm(&mut app).is_err());
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("preferences"), "Preferences stays open");
    assert_eq!(app.ui.ui_scale, scale, "nothing else applied");
    assert_eq!(shown_types(&app.ui).len(), QuickType::ALL.len() - 1);
}

/// A 3×2 table in a text frame, its first column "first", "second", "third" and its first row's second cell "other",
/// the first cell selected; and the `table.insert` result naming it.
fn table_menu_app() -> (DesignApp, Value) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
    let made = app.run("table.insert", json!({"rows": 3, "cols": 2})).unwrap();
    for (r, c, text) in [(0, 0, "first"), (1, 0, "second"), (2, 0, "third"), (0, 1, "other")] {
        app.run("table.setCell", json!({"row": r, "col": c, "text": text})).unwrap();
    }
    select_cells(&mut app, &made, [0, 0], [0, 0]);
    (app, made)
}

fn select_cells(app: &mut DesignApp, made: &Value, rows: [usize; 2], cols: [usize; 2]) {
    app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": rows, "cols": cols})).unwrap();
}

fn menu_table(app: &DesignApp, made: &Value) -> designcraft_doc::Table {
    let story = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
    let id = made["table"].as_u64().unwrap();
    (**app.session.active().unwrap().doc.story(story).unwrap().tables.get(&id).unwrap()).clone()
}

fn journal_calls(app: &DesignApp, from: usize, id: &str) -> Vec<Value> {
    app.session.journal[from..].iter().filter(|(command, _)| command == id).map(|(_, params)| params.clone()).collect()
}

fn undo_len(app: &DesignApp) -> usize {
    app.session.active().unwrap().history.undo.len()
}

/// Table › Insert Row Below, Insert Column Right, Delete › Row and Column, Merge Cells and Unmerge Cells (the Table
/// panel's buttons before): each changes that table, keeps its identity, sends its command once with no parameters
/// and is one undo step that Undo reverses.
#[test]
fn table_menu_insert_delete_merge_and_unmerge_keep_command_payloads_and_one_step_undo() {
    for command in ["table.insertRowBelow", "table.insertColumnRight", "table.deleteRow", "table.deleteColumn", "table.merge", "table.unmerge"] {
        let (mut app, made) = table_menu_app();
        if matches!(command, "table.merge" | "table.unmerge") {
            select_cells(&mut app, &made, [0, 1], [0, 1]);
        }
        if command == "table.unmerge" {
            app.run("table.merge", json!({})).unwrap();
        }
        let before = menu_table(&app, &made);
        let undo = undo_len(&app);
        let journal = app.session.journal.len();
        assert!(menu_enabled(&app, command), "{command} is enabled in the table");
        activate(&mut app, command, &Value::Null);
        let after = menu_table(&app, &made);
        assert_ne!(after, before, "{command} changes the actual table");
        assert_eq!(after.id, before.id);
        assert_eq!(journal_calls(&app, journal, command), [json!({})], "{command}");
        assert_eq!(undo_len(&app), undo + 1, "{command} is one Undo");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(menu_table(&app, &made), before, "Undo restores {command}");
    }
}

/// Table › Convert Cell to Text Cell turns a graphic cell back into a text cell with its text, as one undo step; Convert
/// Cell to Graphic Cell… only asks for a file and changes nothing until one is picked.
#[test]
fn table_menu_graphic_cell_request_is_nonediting_and_text_conversion_is_undoable() {
    let (mut app, made) = table_menu_app();
    let png = designcraft_render::Rendered { width: 2, height: 2, pixels: [255, 0, 0, 255].repeat(4) }.to_png();
    app.run("table.placeGraphic", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "cell.png"})).unwrap();
    let before = menu_table(&app, &made);
    assert!(before.cell(0, 0).unwrap().graphic.is_some());
    let undo = undo_len(&app);
    let journal = app.session.journal.len();
    assert!(menu_enabled(&app, "table.textCell"));
    activate(&mut app, "table.textCell", &Value::Null);
    assert!(menu_table(&app, &made).cell(0, 0).unwrap().graphic.is_none());
    assert_eq!(menu_table(&app, &made).cell(0, 0).unwrap().text, before.cell(0, 0).unwrap().text);
    assert_eq!(journal_calls(&app, journal, "table.textCell"), [json!({})]);
    assert_eq!(undo_len(&app), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(menu_table(&app, &made), before);
    let asked = app.asked.len();
    activate(&mut app, "app.graphicCell", &Value::Null);
    assert_eq!(app.asked.len(), asked + 1, "the file request is queued, never shown by this headless fixture");
    assert_eq!(menu_table(&app, &made), before);
    assert_eq!(undo_len(&app), undo);
    assert!(journal_calls(&app, journal, "table.placeGraphic").is_empty());
}

#[test]
fn window_preferences_refuses_a_bad_value_and_leaves_state_unchanged() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let (spelling, size, collapse) = (app.ui.dynamic_spelling, app.ui.story_editor_size, app.ui.dock_auto_collapse);
    // A non-finite number reaches the command as `null` (serde_json writes NaN and infinity that way) or as text.
    for bad in [Value::Null, json!("NaN"), Value::from(f64::NAN)] {
        let r = app.run("window.preferences", json!({"dynamicSpelling": !spelling, "storyEditorSize": bad}));
        assert!(r.unwrap_err().starts_with("window.preferences: storyEditorSize"));
    }
    let r = app.run("window.preferences", json!({"storyEditorSize": 20, "dynamicSpelling": "yes"}));
    assert!(r.unwrap_err().starts_with("window.preferences: dynamicSpelling"));
    assert!(app.run("window.preferences", json!({"noSuchKey": true})).unwrap_err().contains("unknown preference noSuchKey"));
    assert_eq!((app.ui.dynamic_spelling, app.ui.story_editor_size, app.ui.dock_auto_collapse), (spelling, size, collapse));
    // A size outside the slider's range clamps.
    let r = app.run("window.preferences", json!({"storyEditorSize": 1000})).unwrap();
    assert!(r["storyEditorSize"].as_f64().unwrap() > f64::from(size));
}
