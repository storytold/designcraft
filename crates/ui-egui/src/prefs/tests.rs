use super::*;
use crate::DesignApp;
use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Node, SplitSize};
use serde_json::json;

fn populated() -> UiState {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    app.run("window.panel.move", json!({"panel":"swatches", "anchor":"layers", "zone":"top"})).unwrap();
    app.run("window.panel.close", json!({"panel":"properties"})).unwrap();
    app.ui.ui_scale = 1.5;
    app.ui.language = "ja".into();
    app.ui.custom_workspaces = vec![
        SavedWorkspace { name: "Print".into(), docking: app.ui.docking.clone(), docking_hidden: app.ui.docking_hidden.clone(), ..Default::default() },
        SavedWorkspace { name: "Proof".into(), docking: app.ui.docking.clone(), ..Default::default() },
    ];
    app.ui.workspace_layouts = vec![SavedWorkspace {
        name: "Book".into(),
        docking: app.ui.docking.clone(),
        docking_hidden: app.ui.docking_hidden.clone(),
        ..Default::default()
    }];
    app.ui
}

#[test]
fn saved_preferences_preserve_valid_layouts_and_hidden_origins() {
    let mut original = serde_json::to_value(populated()).unwrap();
    let loaded = UiState::from_preferences_json(&serde_json::to_vec(&original).unwrap()).unwrap();
    original["pdfExport"]["flattenChosen"] = json!(true);
    // Loading reads the old `brightness` into the theme fields once.
    original["themeMigrated"] = json!(true);
    assert_eq!(serde_json::to_value(&loaded).unwrap(), original);
}

#[test]
fn future_layouts_recover_independently_without_resetting_preferences_or_workspaces() {
    let original = populated();
    for field in ["docking", "dockingHidden"] {
        for invalid in [json!({"root":{"FutureLayout":{}}}), json!(false)] {
            let mut saved = serde_json::to_value(&original).unwrap();
            saved[field] = invalid.clone();
            saved["customWorkspaces"][0][field] = invalid.clone();
            saved["workspaceLayouts"][0][field] = invalid;
            assert!(serde_json::from_value::<UiState>(saved.clone()).is_err(), "command parsing remains strict");
            let loaded = UiState::from_preferences_json(&serde_json::to_vec(&saved).unwrap()).unwrap();
            assert_eq!(loaded.ui_scale, 1.5);
            assert_eq!(loaded.language, "ja");
            assert_eq!(loaded.custom_workspaces.len(), 2);
            assert_eq!(loaded.custom_workspaces[0].name, "Print");
            assert_eq!(loaded.custom_workspaces[1].name, "Proof");
            assert_eq!(loaded.custom_workspaces[1].docking, original.custom_workspaces[1].docking);
            assert_eq!(loaded.workspace_layouts.len(), 1, "a remembered workspace arrangement keeps its readable parts");
            assert_eq!(loaded.workspace_layouts[0].name, "Book");
            if field == "docking" {
                assert!(loaded.docking.is_none());
                assert!(loaded.custom_workspaces[0].docking.is_none());
                assert!(loaded.workspace_layouts[0].docking.is_none());
                assert_eq!(loaded.docking_hidden, original.docking_hidden);
                assert_eq!(loaded.custom_workspaces[0].docking_hidden, original.custom_workspaces[0].docking_hidden);
            } else {
                assert!(loaded.docking_hidden.is_empty());
                assert!(loaded.custom_workspaces[0].docking_hidden.is_empty());
                assert!(loaded.workspace_layouts[0].docking_hidden.is_empty());
                assert_eq!(loaded.docking, original.docking);
                assert_eq!(loaded.custom_workspaces[0].docking, original.custom_workspaces[0].docking);
            }
        }
    }
}

#[test]
fn unreadable_hidden_origin_does_not_discard_other_origins() {
    let original = populated();
    let mut saved = serde_json::to_value(&original).unwrap();
    saved["dockingHidden"].as_array_mut().unwrap().push(json!(["futurePanel", {"FutureLocation":{}}]));
    saved["customWorkspaces"][0]["dockingHidden"].as_array_mut().unwrap().push(json!(false));
    let loaded = UiState::from_preferences_json(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(!original.docking_hidden.is_empty());
    assert_eq!(loaded.docking_hidden, original.docking_hidden);
    assert_eq!(loaded.custom_workspaces[0].docking_hidden, original.custom_workspaces[0].docking_hidden);
}

#[test]
fn unreadable_shortcut_sets_are_reported_so_the_file_is_kept() {
    let mut saved = serde_json::to_value(populated()).unwrap();
    assert!(UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap().intact);
    saved.as_object_mut().unwrap().remove("shortcutSets");
    assert!(UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap().intact, "no sets is no loss");
    saved["shortcutSets"] = json!("a later format");
    let read = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(!read.intact);
    assert!(read.ui.shortcut_sets.sets().is_empty(), "the rest of ui.json still loads");
}

#[test]
fn unreadable_docking_is_reported_so_the_file_is_kept() {
    let mut saved = serde_json::to_value(populated()).unwrap();
    assert!(UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap().intact);
    saved["customWorkspaces"][1]["docking"] = json!({"root":{"FutureLayout":{}}});
    assert!(!UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap().intact);
}

/// The dock of a layout in the current shape: the canvas beside a dock at the end edge.
fn dock(layout: &Layout<String>) -> &[Column<String>] {
    assert!(crate::panel_docking::valid(layout), "{layout:?}");
    let Some(Node::Split { first, second, .. }) = &layout.root else { panic!("expected the canvas split: {layout:?}") };
    assert!(matches!(&**first, Node::Tabs { panels, .. } if panels == &["canvas"]));
    let Node::Dock { side: DockEdge::End, columns, .. } = &**second else { panic!("expected an end dock: {second:?}") };
    columns
}

fn panels(column: &Column<String>) -> Vec<Vec<&str>> {
    column.groups.iter().map(|g| g.panels.iter().map(String::as_str).collect()).collect()
}

/// Hand-written pre-trial `ui.json` files: each loads through the app's path with nothing lost.
fn load(saved: serde_json::Value) -> UiState {
    UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).map(|read| read.ui).unwrap()
}

#[test]
fn classic_dock_file_loads_as_its_workspace_default_layout() {
    let ui = load(json!({
        "workspace": "Essentials", "dockTab": "layers", "dockExpanded": true, "openPanel": "swatches",
        "floating": [["glyphs", [100.0, 120.0]]],
    }));
    assert!(ui.docking.is_none());
    let layout = crate::panel_docking::default_layout(&ui);
    let [column] = dock(&layout) else { panic!("{layout:?}") };
    assert_eq!(panels(column), [vec!["properties", "pages", "links"], vec!["layers"]], "the saved flyout is not docked");
    assert!(!column.iconic);
    assert_eq!(layout.floating.len(), 1);
    assert_eq!(crate::panel_docking::window_groups(&layout.floating[0])[0].panels, ["glyphs"]);
    assert_eq!(layout.floating[0].rect.min, egui::pos2(100.0, 120.0));
    // A file from before workspaces had named groups: the workspace's groups, not Essentials' column.
    let ui = load(json!({"workspace": "Book", "dockTab": "layers", "dockExpanded": true}));
    let layout = crate::panel_docking::default_layout(&ui);
    let columns = dock(&layout);
    let [open, column] = columns else { panic!("{:?}", columns.iter().map(panels).collect::<Vec<_>>()) };
    assert!(!open.iconic);
    assert!(column.iconic && column.groups.iter().any(|g| g.panels.iter().any(|p| p == "book")), "{:?}", panels(column));
}

/// An `openPanel` that was the flyout open at quit is not docked below Properties.
#[test]
fn a_flyout_open_at_quit_is_not_docked() {
    let ui = load(json!({
        "workspace": "Essentials", "dockExpanded": true, "openPanel": "stroke",
        "customWorkspaces": [
            {"name": "Mine", "dockExpanded": true, "openPanel": "effects"},
            {"name": "Proof", "dockExpanded": true, "openPanel": "swatches"},
        ],
    }));
    assert_eq!(ui.open_panel, None);
    let layout = crate::panel_docking::default_layout(&ui);
    assert_eq!(panels(&dock(&layout)[0]), [vec!["properties", "pages", "links"], vec!["layers"]], "Stroke is not docked");
    assert!(ui.custom_workspaces.iter().all(|w| w.open_panel.is_none()));
    let ui = load(json!({"workspace": "Proof", "openPanel": "swatches", "customWorkspaces": [{"name": "Proof", "openPanel": "swatches"}]}));
    assert_eq!(ui.open_panel, None);
}

#[test]
fn dock_only_layout_becomes_the_main_column() {
    let ui = load(json!({
        "dockExpanded": true,
        "docking": {"root": {"Tabs": {"panels": ["properties", "pages", "layers", "swatches"], "active": 3}}, "floating": []},
        "customWorkspaces": [{
            "name": "Split", "dockExpanded": true,
            "docking": {"root": {"Split": {"axis": "Horizontal", "size": {"Ratio": 0.5},
                "first": {"Tabs": {"panels": ["links"], "active": 0}},
                "second": {"Split": {"axis": "Vertical", "size": {"Ratio": 0.5},
                    "first": {"Tabs": {"panels": ["properties", "pages"], "active": 1}},
                    "second": {"Stack": {"entries": [
                        {"panel": "layers", "open": true, "height": null},
                        {"panel": "swatches", "open": false, "height": 120.0}]}}}}}},
                "floating": []},
        }],
    }));
    let [column] = dock(ui.docking.as_ref().unwrap()) else { panic!("{:?}", ui.docking) };
    assert_eq!(panels(column), [vec!["properties", "pages", "layers", "swatches"]], "Essentials has no rail to add");
    assert_eq!(column.groups[0].active, 3);
    assert!(!column.iconic);

    // Splits: a vertical split stacks groups in one column, a horizontal one adds a column
    // (the dock lists columns from the window edge inwards).
    let columns = dock(ui.custom_workspaces[0].docking.as_ref().unwrap());
    assert_eq!(panels(&columns[0]), [vec!["properties", "pages"], vec!["layers"], vec!["swatches"]]);
    assert_eq!(columns[0].groups[0].active, 1);
    assert!(columns[0].groups[2].minimized && columns[0].groups[2].height == Some(120.0), "a closed accordion entry stays minimized");
    assert_eq!(panels(&columns[1]), [vec!["links"]]);
    assert_eq!(columns.len(), 2, "each panel appears once");
}

#[test]
fn icon_groups_become_the_iconic_column_in_order() {
    let ui = load(json!({
        "dockExpanded": true,
        "iconGroups": [["pages", "layers"], ["properties", "swatches", "color"]],
        "docking": {"root": {"Tabs": {"panels": ["properties"], "active": 0}}, "floating": []},
    }));
    let columns = dock(ui.docking.as_ref().unwrap());
    assert_eq!(columns.len(), 2);
    assert_eq!(panels(&columns[0]), [vec!["properties"]]);
    assert!(columns[1].iconic);
    assert_eq!(panels(&columns[1]), [vec!["pages", "layers"], vec!["swatches", "color"]]);
}

#[test]
fn collapsed_dock_makes_the_main_column_iconic() {
    let ui = load(json!({
        "dockExpanded": false,
        "docking": {"root": {"Tabs": {"panels": ["properties", "pages", "layers"], "active": 0}}, "floating": []},
    }));
    let columns = dock(ui.docking.as_ref().unwrap());
    assert_eq!(panels(&columns[0]), [vec!["properties", "pages", "layers"]]);
    assert!(columns.iter().all(|c| c.iconic));
}

#[test]
fn floating_windows_and_hidden_places_survive_the_migration() {
    let saved = json!({
        "dockExpanded": true,
        "floating": [["glyphs", [40.0, 60.0]], ["character", [40.0, 60.0]], ["tabs", [10.0, 20.0]]],
        "docking": {
            "root": {"Tabs": {"panels": ["properties", "pages", "layers"], "active": 0}},
            "floating": [{"panels": ["glyphs", "character"], "active": 1, "rect": [40.0, 60.0, 300.0, 400.0]}],
        },
        "dockingHidden": {"color": {"floating": null, "anchor": "layers", "placement": {"Split": "Bottom"},
            "size": {"Ratio": 0.5}, "stack": null}},
    });
    let read = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(read.intact, "converting is not a loss");
    let ui = read.ui;
    let layout = ui.docking.clone().unwrap();
    let columns = dock(&layout);
    assert_eq!(layout.floating.len(), 1);
    assert_eq!(crate::panel_docking::window_groups(&layout.floating[0])[0].panels, ["glyphs", "character"]);
    assert_eq!(crate::panel_docking::window_groups(&layout.floating[0])[0].active, 1);
    assert_eq!(layout.floating[0].rect, egui::Rect::from_min_size(egui::pos2(40.0, 60.0), egui::vec2(300.0, 400.0)));
    assert_eq!(ui.floating, [("tabs".to_string(), [10.0, 20.0])], "the layout holds the floating dock panels");
    assert!(ui.docking_hidden.contains_key("color") && !layout.contains(&"color".to_string()), "a closed panel stays closed");
    assert!(columns.iter().flat_map(|c| &c.groups).all(|g| g.panels != ["glyphs"]));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    app.ui = ui;
    app.run("window.panel", json!({"panel": "color"})).unwrap();
    assert!(app.ui.docking.as_ref().unwrap().contains(&"color".to_string()));
    assert!(!app.ui.docking_hidden.contains_key("color"));
    // Saved again, the file is in the current shape and loads unchanged.
    let again = UiState::from_preferences_json(&serde_json::to_vec(&app.ui).unwrap()).unwrap();
    assert_eq!(again.docking, app.ui.docking);
}

/// Floating windows saved as a stack of groups (`groups`, before floating windows held split trees) load as one window
/// of those groups in order, each keeping its height (a window is one column of groups now, where the earlier loader
/// made a vertical split sized by those heights); a window whose groups were all minimized loads minimized.
#[test]
fn floating_stacks_of_groups_load_as_windows_of_stacked_groups() {
    let mut saved = serde_json::to_value(UiState::default()).unwrap();
    let rail = UiState { rail: Some(vec![vec!["effects".into()]]), ..UiState::default() };
    let mut docking = serde_json::to_value(crate::panel_docking::default_layout(&rail)).unwrap();
    docking["floating"] = json!([
        {"groups": [
            {"panels": ["swatches", "color"], "active": 1, "minimized": false, "height": 300.0},
            {"panels": ["stroke"], "active": 0, "minimized": false, "height": 100.0},
        ], "rect": [400.0, 100.0, 280.0, 440.0]},
        {"groups": [{"panels": ["glyphs"], "active": 0, "minimized": true, "height": null}], "rect": [40.0, 60.0, 300.0, 400.0]},
    ]);
    saved["docking"] = docking;
    let read = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(read.intact);
    let layout = read.ui.docking.clone().unwrap();
    dock(&layout);
    let stacked = crate::panel_docking::window_groups(&layout.floating[0]);
    let held: Vec<_> = stacked.iter().map(|g| (g.panels.clone(), g.active, g.height, g.minimized)).collect();
    assert_eq!(
        held,
        [(vec!["swatches".to_string(), "color".to_string()], 1, Some(300.0), false), (vec!["stroke".to_string()], 0, Some(100.0), false)]
    );
    assert_eq!(layout.floating[0].rect, egui::Rect::from_min_size(egui::pos2(400.0, 100.0), egui::vec2(280.0, 440.0)));
    assert!(layout.floating[1].groups().iter().all(|g| g.minimized));
    let again = UiState::from_preferences_json(&serde_json::to_vec(&read.ui).unwrap()).unwrap();
    assert_eq!(again.docking, read.ui.docking);
}

/// An old layout that cannot be converted gives way to the workspace's default and is
/// reported, so the file it came from is kept.
#[test]
fn an_old_layout_that_cannot_be_converted_is_reported() {
    let saved = json!({"docking": {"root": {"Tabs": {"panels": ["properties", "properties"], "active": 0}}, "floating": []}});
    let read = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(!read.intact);
    assert_eq!(read.ui.docking, None);
}

/// `dockingHidden` as an object keyed by panel (files before the dock model's `Workspace::hidden`
/// list) loads as the list, drops only its unreadable entries and saves as the list.
#[test]
fn hidden_panels_keyed_by_panel_load_as_the_workspace_list() {
    let place = json!({"floating": null, "anchor": "layers", "placement": {"Split": "Bottom"}, "size": {"Ratio": 0.5}, "stack": null});
    let saved = json!({
        "dockingHidden": {"color": place, "swatches": place, "futurePanel": {"FutureLocation": {}}},
        "customWorkspaces": [{"name": "Old", "dockingHidden": {"stroke": place}}],
    });
    let read = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(!read.intact, "the unreadable entry is reported so the file is kept");
    let ui = read.ui;
    assert_eq!(ui.docking_hidden.keys().collect::<Vec<_>>(), ["color", "swatches"]);
    assert_eq!(ui.custom_workspaces[0].docking_hidden.keys().collect::<Vec<_>>(), ["stroke"]);
    let written = serde_json::to_value(&ui).unwrap();
    assert_eq!(written["dockingHidden"][0][0], "color");
    let workspace: craft_behavior::dock::Workspace<String> =
        serde_json::from_value(json!({"layout": {"root": null, "floating": []}, "hidden": written["dockingHidden"]})).unwrap();
    assert_eq!(workspace.hidden(), ui.docking_hidden.0.as_slice(), "the same shape as the dock model's Workspace::hidden");
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    app.ui = ui;
    app.run("window.panel", json!({"panel": "color"})).unwrap();
    assert!(app.ui.docking.as_ref().unwrap().contains(&"color".to_string()));
    assert!(!app.ui.docking_hidden.contains_key("color"));
}

#[test]
fn unrelated_malformed_preferences_are_still_rejected() {
    assert!(UiState::from_preferences_json(br#"{"uiScale":"invalid","docking":false}"#).is_err());
    assert!(UiState::from_preferences_json(br#"{"customWorkspaces":false}"#).is_err());
}

#[test]
fn hidden_panels_is_not_persisted_across_restarts() {
    let read = UiState::read_preferences(br#"{"hiddenPanels":1}"#).unwrap();
    assert!(read.intact);
    assert_eq!(read.ui.hidden_panels, 0);
    let mut ui = read.ui;
    ui.hidden_panels = 2;
    let saved = serde_json::to_value(&ui).unwrap();
    assert!(saved.get("hiddenPanels").is_none());
}

#[test]
fn read_preferences_migrates_named_pdf_preset_flatten_and_keeps_custom() {
    for preset in ["Desktop Printing", "Commercial Printing", "Screen and Email", "PDF/X-4", "PDF/A-2b"] {
        for saved_flatten in ["high", ""] {
            let saved = json!({
                "flattener": "low",
                "pdfExport": { "preset": preset, "flatten": saved_flatten }
            });
            let ui = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap().ui;
            assert_eq!(ui.pdf_export.flatten, "", "{preset} ({saved_flatten:?}) should use live transparency");
            assert!(ui.pdf_export.flatten_chosen, "{preset} ({saved_flatten:?}) should mark flatten as chosen");
            assert_eq!(ui.pdf_export.resolved_flatten(&ui.flattener), "");
        }
    }

    let saved_default = json!({ "flattener": "low" });
    let ui_default = UiState::read_preferences(&serde_json::to_vec(&saved_default).unwrap()).unwrap().ui;
    assert_eq!(ui_default.pdf_export.flatten, "");
    assert!(ui_default.pdf_export.flatten_chosen);
    assert_eq!(ui_default.pdf_export.resolved_flatten(&ui_default.flattener), "");

    for saved_flatten in ["", "high"] {
        let saved_x1a = json!({
            "pdfExport": { "preset": "PDF/X-1a:2003", "flatten": saved_flatten }
        });
        let ui_x1a = UiState::read_preferences(&serde_json::to_vec(&saved_x1a).unwrap()).unwrap().ui;
        assert_eq!(ui_x1a.pdf_export.flatten, "high");
        assert!(ui_x1a.pdf_export.flatten_chosen);
    }

    let saved_x1a_global_high = json!({
        "flattener": "high",
        "pdfExport": { "preset": "PDF/X-1a:2003", "flatten": "", "flattenChosen": false }
    });
    let ui_x1a_global = UiState::read_preferences(&serde_json::to_vec(&saved_x1a_global_high).unwrap()).unwrap().ui;
    assert!(ui_x1a_global.pdf_export.uses_global_flatten());
    assert_eq!(ui_x1a_global.pdf_export.resolved_flatten(&ui_x1a_global.flattener), "high");

    let saved_custom = json!({
        "flattener": "low",
        "pdfExport": { "preset": "Custom", "flatten": "" }
    });
    let ui_custom_global = UiState::read_preferences(&serde_json::to_vec(&saved_custom).unwrap()).unwrap().ui;
    assert_eq!(ui_custom_global.pdf_export.flatten, "");
    assert!(!ui_custom_global.pdf_export.flatten_chosen);
    assert_eq!(ui_custom_global.pdf_export.resolved_flatten(&ui_custom_global.flattener), "low");

    let saved_custom_medium = json!({
        "pdfExport": { "preset": "Custom", "flatten": "medium" }
    });
    let ui_custom = UiState::read_preferences(&serde_json::to_vec(&saved_custom_medium).unwrap()).unwrap().ui;
    assert_eq!(ui_custom.pdf_export.flatten, "medium");
    assert!(!ui_custom.pdf_export.flatten_chosen);

    // Loading preferences syncs the Edit › Transparency Flattener Presets menu checkmark immediately.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    let old_desktop = json!({
        "flattener": "low",
        "pdfExport": { "preset": "Desktop Printing", "flatten": "" }
    });
    app.ui = UiState::read_preferences(&serde_json::to_vec(&old_desktop).unwrap()).unwrap().ui;
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": ""})), Some(true));
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(false));

    let old_x1a = json!({
        "flattener": "low",
        "pdfExport": { "preset": "PDF/X-1a:2003", "flatten": "" }
    });
    app.ui = UiState::read_preferences(&serde_json::to_vec(&old_x1a).unwrap()).unwrap().ui;
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(false));

    app.ui = ui_custom_global;
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(true));
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": ""})), Some(false));
}

fn read_pdf_export(pdf_export: serde_json::Value) -> crate::PdfExportSettings {
    let bytes = serde_json::to_vec(&json!({ "pdfExport": pdf_export })).unwrap();
    UiState::from_preferences_json(&bytes).unwrap().pdf_export
}

#[test]
fn export_pdf_compression_of_earlier_settings_is_migrated() {
    // The boolean shape: Bicubic Downsampling on or off, and Image Quality `lossless` as ZIP.
    let pdf = read_pdf_export(json!({
        "preset": "Custom",
        "colorDownsample": true, "colorPpi": "200", "colorAbove": "", "colorQuality": "lossless",
        "grayDownsample": false, "grayPpi": "150", "grayAbove": "225", "grayQuality": "low",
        "monoDownsample": false, "monoPpi": "600", "monoAbove": "900",
    }));
    assert_eq!((pdf.color_downsample.as_str(), pdf.color_compression.as_str(), pdf.color_quality.as_str()), ("bicubic", "zip", "maximum"));
    assert_eq!((pdf.color_ppi.as_str(), pdf.color_above.as_str()), ("200", ""));
    assert_eq!((pdf.gray_downsample.as_str(), pdf.gray_compression.as_str(), pdf.gray_quality.as_str()), ("none", "jpeg", "low"));
    assert_eq!((pdf.mono_downsample.as_str(), pdf.mono_ppi.as_str()), ("none", "600"));

    // Saved before Compression existed: the named preset's values, not the defaults.
    let pdf = read_pdf_export(json!({ "preset": "Screen and Email", "standard": "none" }));
    assert_eq!((pdf.color_ppi.as_str(), pdf.color_compression.as_str(), pdf.gray_quality.as_str()), ("100", "jpeg", "low"));
    assert_eq!((pdf.mono_ppi.as_str(), pdf.mono_above.as_str()), ("300", "450"));
    let pdf = read_pdf_export(json!({ "preset": "Custom" }));
    assert_eq!((pdf.color_ppi.as_str(), pdf.color_compression.as_str(), pdf.mono_ppi.as_str()), ("300", "auto", "1200"));
    // The legacy `compressImages: true` stays JPEG for colour and grey.
    let pdf = read_pdf_export(json!({ "preset": "Custom", "compressImages": true }));
    assert_eq!((pdf.color_compression.as_str(), pdf.color_quality.as_str()), ("jpeg", "high"));
    assert_eq!((pdf.gray_compression.as_str(), pdf.gray_quality.as_str()), ("jpeg", "high"));
    assert_eq!(pdf.mono_ppi.as_str(), "1200");
}

/// Screen and Email settings saved before the preset converted to sRGB take its conversion, also
/// over a CMYK conversion the preset used to leave as it was; Custom settings keep theirs.
#[test]
fn saved_screen_and_email_settings_convert_to_srgb() {
    for old in [json!("none"), json!({"conversion": "preserveNumbers", "destination": designcraft_color::cms::GENERIC_CMYK})] {
        let saved = match &old {
            serde_json::Value::String(c) => json!({ "preset": "Screen and Email", "colorConversion": c }),
            o => json!({ "preset": "Screen and Email", "colorConversion": o["conversion"], "destination": o["destination"] }),
        };
        let pdf = read_pdf_export(saved);
        assert_eq!((pdf.color_conversion.as_str(), pdf.destination.as_str()), ("destination", designcraft_color::cms::SRGB), "{old}");
    }
    // The legacy `compressImages` marks the settings Custom, but the file named the preset.
    let pdf = read_pdf_export(json!({ "preset": "Screen and Email", "compressImages": true }));
    assert_eq!(
        (pdf.preset.as_str(), pdf.color_conversion.as_str(), pdf.destination.as_str()),
        ("Custom", "destination", designcraft_color::cms::SRGB)
    );
    let pdf = read_pdf_export(json!({ "preset": "Custom", "colorConversion": "none" }));
    assert_eq!(pdf.color_conversion, "none");
}

/// A named preset whose values the legacy `compressImages` changes is migrated as Custom, so picking the preset again
/// visibly changes the settings; without the flag the preset keeps its name.
#[test]
fn export_pdf_legacy_compress_images_over_a_preset_is_custom() {
    let pdf = read_pdf_export(json!({ "preset": "Screen and Email", "compressImages": true }));
    assert_eq!(pdf.preset, "Custom");
    assert_eq!((pdf.color_ppi.as_str(), pdf.color_compression.as_str(), pdf.color_quality.as_str()), ("100", "jpeg", "high"));
    let pdf = read_pdf_export(json!({ "compressImages": true }));
    assert_eq!(pdf.preset, "Custom", "the default preset's values change too");
    let pdf = read_pdf_export(json!({ "preset": "Screen and Email", "compressImages": false }));
    assert_eq!(pdf.preset, "Screen and Email");
}

/// The legacy `compressImages` marks a named preset Custom, but the flattener migration still goes
/// by the preset the file named: Screen and Email keeps live transparency under a global flattener.
#[test]
fn a_compress_images_preset_keeps_its_flattener_migration() {
    let saved = json!({ "flattener": "low", "pdfExport": { "preset": "Screen and Email", "compressImages": true, "flatten": "" } });
    let ui = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap().ui;
    assert_eq!(ui.pdf_export.preset, "Custom");
    assert_eq!(ui.pdf_export.resolved_flatten(&ui.flattener), "", "live transparency, not the global flattener");
}

/// The canvas beside a dock of `columns`, as v0.22 saved a layout.
fn saved_layout(columns: Vec<Column<String>>) -> Layout<String> {
    let root = Node::split(Axis::X, SplitSize::FixedSecond(300.0), Node::tabs(vec!["canvas".to_string()], 0), Node::dock(DockEdge::End, columns));
    Layout::new(Some(root), Vec::new())
}

fn groups(names: &[&[&str]]) -> Vec<Group<String>> {
    names.iter().map(|g| Group::new(g.iter().map(ToString::to_string).collect(), 0)).collect()
}

/// The layout v0.22 saved for Essentials or Advanced once the user changed it: Properties · Pages · Layers beside an
/// icon rail of every other dock panel.
fn every_panel_rail() -> Layout<String> {
    let open: &[&str] = &["properties", "pages", "layers"];
    let rail: Vec<&[&str]> =
        crate::dock::DOCK_TABS.iter().chain(crate::dock::ICON_PANELS).map(|p| std::slice::from_ref(&p.0)).filter(|p| !open.contains(&p[0])).collect();
    saved_layout(vec![Column::new(groups(&[open])), Column::new(groups(&rail)).with_iconic(true)])
}

/// Preferences from v0.22, which kept a built-in workspace's layout once the user changed it, and Typography's earlier
/// groups: the window's built-in workspace starts as Reset Workspace shows it, with the bars Preferences sets kept. A
/// custom workspace keeps its layout, and once read the file is current.
#[test]
fn built_in_workspaces_from_an_earlier_version_start_as_reset() {
    let old_typography: &[&[&str]] = &[&["pages", "layers", "swatches"], &["glyphs", "textWrap"], &["stroke", "gradient"]];
    let typography_layout = saved_layout(vec![Column::new(groups(old_typography)).with_iconic(true)]);
    for (workspace, icon_groups, layout, dropped) in [
        ("Essentials", json!(null), every_panel_rail(), "glyphs"),
        ("Advanced", json!(null), every_panel_rail(), "glyphs"),
        ("Typography", json!(old_typography), typography_layout, "textWrap"),
    ] {
        for customized in [true, false] {
            let mut saved = json!({
                "workspace": workspace, "controlBar": true, "dockExpanded": icon_groups.is_null(), "iconGroups": icon_groups,
                "toolsDoubleColumn": true, "taskBar": false,
            });
            if customized {
                saved["docking"] = serde_json::to_value(&layout).unwrap();
            }
            let read = UiState::read_preferences(&serde_json::to_vec(&saved).unwrap()).unwrap();
            assert!(read.intact, "{workspace}: a reset is not a loss");
            let ui = read.ui;
            assert!(ui.docking.is_none(), "{workspace} ({customized})");
            assert!(ui.tools_double_column && !ui.task_bar, "{workspace}: the bars Preferences sets stay");
            let shown = crate::panel_docking::default_layout(&ui);
            assert!(!shown.contains(&dropped.to_string()), "{workspace} ({customized}): {dropped} is not in the workspace");
            let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
            app.ui = ui;
            app.run("window.resetWorkspace", json!({})).unwrap();
            assert_eq!(shown, crate::panel_docking::default_layout(&app.ui), "{workspace} ({customized}): as Reset Workspace shows it");
        }
    }
    // A custom workspace keeps its layout.
    let layout = serde_json::to_value(every_panel_rail()).unwrap();
    let ui = load(json!({"workspace": "Mine", "docking": layout.clone(), "customWorkspaces": [{"name": "Mine", "docking": layout.clone()}]}));
    assert_eq!(ui.docking, Some(every_panel_rail()));
    assert_eq!(ui.custom_workspaces[0].docking, Some(every_panel_rail()));
    // Read once, the file is current: a built-in workspace's arrangement saved from now on stays.
    let mut ui = load(json!({"workspace": "Advanced", "docking": layout}));
    ui.docking = Some(every_panel_rail());
    let again = UiState::from_preferences_json(&serde_json::to_vec(&ui).unwrap()).unwrap();
    assert_eq!(again.docking, Some(every_panel_rail()));
}
