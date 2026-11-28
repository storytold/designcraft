use super::*;

#[test]
fn paragraph_style_settings_show_captured_color_and_pending_spacing_without_changing_the_document() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":"Heading"})).unwrap();
    app.run("text.select", json!({"story":f["story"],"anchor":0,"focus":7})).unwrap();
    app.run("type.char", json!({"fontFamily":"Source Sans 3","fontStyle":"Bold","size":16,"fill":"[Paper]"})).unwrap();
    app.run("style.paragraph.create", json!({"name":"Header","fromSelection":true})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let style = doc.styles.para("Header").unwrap();
    let mut d = Dialog::new("paragraphStyleOptions", json!({"name":"Header"}));
    let summary = paragraph_style_summary("", &d, style, &doc.styles);
    for value in ["Source Sans 3", "Bold", "16 pt", "[Paper]"] {
        assert!(summary.contains(value), "{summary}");
    }
    assert!(summary.len() < 250, "default attributes do not swamp the captured settings: {summary}");
    d.fields.insert("c.fill".into(), json!("[Registration]"));
    d.fields.insert("p.spaceAfter".into(), json!(4.5));
    let summary = paragraph_style_summary("", &d, style, &doc.styles);
    assert!(summary.contains("[Registration]") && !summary.contains("[Paper]"), "{summary}");
    assert!(summary.contains("4.5 pt"), "{summary}");
    assert_eq!(app.session.doc().unwrap().doc, doc);
}

/// A dialog opened without the menu's fields has no `useDefaults` field at all. Confirming it
/// with no layer unticked must keep the file's defaults, not choose every layer explicitly:
/// an implicit all-on choice is rejected for a PDF without layers, so the command's error
/// tells the two apart.
#[test]
fn layer_options_confirm_without_the_menu_fields_keeps_file_defaults() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "pages": 1})).unwrap();
    let pdf = app.run("file.exportPdf", json!({})).unwrap()["base64"].clone();
    let placed = app.run("file.place", json!({"base64": pdf, "name": "plain.pdf", "x": 0, "y": 0, "width": 100})).unwrap();
    let id = designcraft_doc::ItemId(placed["id"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [placed["id"]]})).unwrap();
    app.ui.dialog = Some(Dialog::new("layerOptions", json!({})));
    confirm(&mut app).unwrap();
    assert!(!app.session.doc().unwrap().doc.item(id).unwrap().has_pdf_layer_override(), "an untouched dialog keeps the file defaults");
    // The menu's own dialog still asks for an explicit all-on choice when that is the state
    // it was opened in; a layerless PDF refuses it rather than accepting an empty override.
    app.ui.dialog = Some(Dialog::new("layerOptions", json!({"useDefaults": false, "layers": []})));
    let err = confirm(&mut app).unwrap_err();
    assert!(err.contains("could not be changed"), "{err}");
    assert!(!app.session.doc().unwrap().doc.item(id).unwrap().has_pdf_layer_override(), "a layerless PDF never takes an explicit choice");
}

#[test]
fn paragraph_style_settings_compare_with_the_chosen_parent() {
    let mut styles = designcraft_doc::Styles::default();
    styles.paragraph.push(designcraft_doc::ParagraphStyle {
        name: "Parent".into(),
        chars: designcraft_doc::CharAttrs { size: Some(20.0), ..Default::default() },
        based_on: None,
        next_style: None,
        para: Default::default(),
        shortcut: String::new(),
    });
    let style = designcraft_doc::ParagraphStyle {
        name: "Child".into(),
        based_on: Some("Parent".into()),
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    };
    let d = Dialog::new("paragraphStyleOptions", json!({"name":"Child"}));
    assert_eq!(paragraph_style_summary("", &d, &style, &styles), "Parent");
}

#[test]
fn step_and_repeat_dialog_previews_and_makes_the_copies_as_one_undo_step() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [72, 600, 540, 640]})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    let open = |app: &mut DesignApp| {
        crate::menus::activate(app, "edit.stepAndRepeat", &Value::Null);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(STEP_AND_REPEAT));
    };
    let set = |app: &mut DesignApp, k: &str, v: Value| {
        app.ui.dialog.as_mut().unwrap().fields.insert(k.into(), v);
    };
    let items = |app: &DesignApp| app.session.doc().unwrap().doc.spreads[0].items.len();
    let undo = |app: &DesignApp| app.session.doc().unwrap().history.undo.len();
    let (n0, u0) = (items(&app), undo(&app));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    open(&mut app);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in ["Step and Repeat", "Repeat", "Count:", "Create as a grid", "Offset", "Vertical:", "Horizontal:", "Preview", "OK", "Cancel"] {
        visible_label(&labels, screen, expected);
    }
    // Preview: the copies show, and change with the fields, without an undo step.
    set(&mut app, "count", json!("5"));
    set(&mut app, "vertical", json!("-0.75 in"));
    set(&mut app, "horizontal", json!("0"));
    set(&mut app, "preview", json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!((items(&app), undo(&app)), (n0 + 5, u0));
    set(&mut app, "count", json!("3"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(items(&app), n0 + 3);
    set(&mut app, "preview", json!(false));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(items(&app), n0, "Preview off takes them away");
    set(&mut app, "preview", json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(items(&app), n0 + 3);
    // Cancel puts the document back.
    cancel(&mut app);
    assert!(app.ui.dialog.is_none());
    assert_eq!((items(&app), undo(&app)), (n0, u0));
    // OK after a preview makes the copies once, as one undo step, 0.75 in apart.
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    open(&mut app);
    set(&mut app, "count", json!("2"));
    set(&mut app, "vertical", json!("-0.75 in"));
    set(&mut app, "horizontal", json!("0"));
    set(&mut app, "preview", json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let r = confirm(&mut app).unwrap();
    assert_eq!((items(&app), undo(&app)), (n0 + 2, u0 + 1));
    let last = r["ids"][1].as_u64().unwrap();
    let top = app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(last)).unwrap().bounds().min_y();
    assert!((top - (600.0 - 108.0)).abs() < 1e-6, "{top}");
    // Create as a grid: Rows × Columns cells, the original being one.
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    open(&mut app);
    set(&mut app, "grid", json!(true));
    set(&mut app, "rows", json!("2"));
    set(&mut app, "columns", json!("3"));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Rows:");
    visible_label(&labels, screen, "Columns:");
    assert_eq!(confirm(&mut app).unwrap()["created"], 5);
    // A value that isn't a measure keeps the dialog open and says so.
    open(&mut app);
    set(&mut app, "vertical", json!("up"));
    assert!(confirm(&mut app).is_err());
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("status"), "Invalid value: up");
}

/// A three-page document in `units` with Document Setup open.
fn document_setup_app(units: &str) -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": units, "verticalUnits": units})).unwrap();
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    app
}

fn setup_fields(app: &mut DesignApp, fields: Value) {
    let d = app.ui.dialog.as_mut().unwrap();
    for (k, v) in fields.as_object().unwrap() {
        d.fields.insert(k.clone(), v.clone());
    }
}

/// File › File Info opens filled from the document and OK stores what was typed; Export PDF
/// then names the file after the document and takes the PDF's title from File Info.
#[test]
fn file_info_dialog_stores_the_fields_and_titles_the_pdf() {
    use std::sync::{Arc, Mutex};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "flyer-v3"})).unwrap();
    app.run("file.info", json!({"author": "Ana Ruiz", "keywords": ["spring", "shoes"]})).unwrap();
    crate::menus::activate(&mut app, "file.info", &Value::Null);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.id, "fileInfo");
    assert_eq!((d.s("documentTitle"), d.s("author"), d.s("keywords")), (String::new(), "Ana Ruiz".into(), "spring; shoes".into()));
    setup_fields(&mut app, json!({"documentTitle": "Spring Catalog", "author": "", "keywords": "spring, catalog", "description": "Shoes"}));
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
    let info = app.session.active().unwrap().doc.file_info.clone();
    assert_eq!((info.document_title.as_str(), info.author.as_str(), info.description.as_str()), ("Spring Catalog", "", "Shoes"));
    assert_eq!(info.keywords, ["spring", "catalog"]);
    // Keywords left as shown stay as they are, even one with a comma in it.
    app.run("file.info", json!({"keywords": ["Washington, DC", "map"]})).unwrap();
    crate::menus::activate(&mut app, "file.info", &Value::Null);
    setup_fields(&mut app, json!({"author": "Studio"}));
    confirm(&mut app).unwrap();
    let info = app.session.active().unwrap().doc.file_info.clone();
    assert_eq!((info.author.as_str(), info.keywords.clone()), ("Studio", vec!["Washington, DC".to_string(), "map".to_string()]));
    // Another keyword edited: the one with a comma in it still stays one keyword.
    crate::menus::activate(&mut app, "file.info", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("keywords"), "Washington, DC; map");
    setup_fields(&mut app, json!({"keywords": "Washington, DC; atlas"}));
    confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().doc.file_info.keywords, ["Washington, DC", "atlas"]);

    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |_: &str, bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }));
    let names: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let asked = names.clone();
    app.answer_dialogs(move |request| match request {
        craft_dialogs::Request::File(dialog) => {
            asked.lock().unwrap().push(dialog.file_name.clone().unwrap_or_default());
            craft_dialogs::Answer::Paths(vec!["/tmp/designcraft-file-info.pdf".into()])
        }
        craft_dialogs::Request::Message(_) => craft_dialogs::Answer::Message(craft_dialogs::MessageResult::Yes),
    });
    open_pdf_export(&mut app);
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(names.lock().unwrap().as_slice(), ["flyer-v3.pdf"]);
    let pdf = String::from_utf8_lossy(&writes.lock().unwrap()[0]).into_owned();
    assert!(pdf.contains("/Title(Spring Catalog)") && !pdf.contains("/Title(flyer-v3)"), "the PDF's title is File Info's");
    // A title given to the export is the PDF's title, even when it is the document's name.
    open_pdf_export(&mut app);
    setup_fields(&mut app, json!({"title": "flyer-v3"}));
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    let asked = names.lock().unwrap().last().cloned().unwrap_or_default();
    assert_eq!(std::path::Path::new(&asked).file_name().and_then(|n| n.to_str()), Some("flyer-v3.pdf"), "{asked}");
    let pdf = String::from_utf8_lossy(&writes.lock().unwrap()[1]).into_owned();
    assert!(pdf.contains("/Title(flyer-v3)") && !pdf.contains("/Title(Spring Catalog)"), "the given title wins");
}

/// File Info's OK stores the fields in the document the dialog was opened for, even when
/// another document became active meanwhile; once that document has closed, OK stores nothing.
#[test]
fn file_info_dialog_stores_into_the_document_it_was_opened_for() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "first"})).unwrap();
    crate::menus::activate(&mut app, "file.info", &Value::Null);
    app.run("file.new", json!({"title": "second"})).unwrap();
    setup_fields(&mut app, json!({"author": "Ana Ruiz"}));
    confirm(&mut app).unwrap();
    let docs = app.session.documents();
    let author = |title: &str| docs.iter().find(|d| d.doc.title == title).map(|d| d.doc.file_info.author.clone());
    assert_eq!((author("first").as_deref(), author("second").as_deref()), (Some("Ana Ruiz"), Some("")));
    assert_eq!(app.session.active().map(|d| d.doc.title.as_str()), Some("second"), "the active document stays active");

    crate::menus::activate(&mut app, "file.info", &Value::Null);
    app.run("file.close", json!({})).unwrap();
    setup_fields(&mut app, json!({"author": "Studio"}));
    confirm(&mut app).unwrap();
    assert!(app.session.documents().iter().all(|d| d.doc.file_info.author != "Studio"), "the dialog's document closed");
}

/// File Info opened through `ui.dialog.open` with only some fields stores only those fields;
/// the others keep what the document holds.
#[test]
fn file_info_opened_with_some_fields_keeps_the_others() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("file.info", json!({"documentTitle": "Spring Catalog", "keywords": ["spring", "shoes"]})).unwrap();
    assert_eq!(ctl(&mut app, "ui.dialog.open", json!({"id": "fileInfo", "fields": {"author": "Ana Ruiz", "description": ""}}))["ok"], true);
    confirm(&mut app).unwrap();
    let info = app.session.active().unwrap().doc.file_info.clone();
    assert_eq!((info.document_title.as_str(), info.author.as_str(), info.description.as_str()), ("Spring Catalog", "Ana Ruiz", ""));
    assert_eq!(info.keywords, ["spring", "shoes"]);
}

/// Fields given to `ui.dialog.open` as JSON other than text reach `file.info` as they are: a
/// keyword list stays a list, and `null` clears a field.
#[test]
fn file_info_opened_with_a_keyword_list_stores_the_list() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("file.info", json!({"author": "Ana Ruiz"})).unwrap();
    let fields = json!({"keywords": ["Washington, DC", "map"], "author": null});
    assert_eq!(ctl(&mut app, "ui.dialog.open", json!({"id": "fileInfo", "fields": fields}))["ok"], true);
    confirm(&mut app).unwrap();
    let info = app.session.active().unwrap().doc.file_info.clone();
    assert_eq!(info.keywords, ["Washington, DC", "map"]);
    assert_eq!(info.author, "");
}

/// File Info's OK for a document that is not the active one leaves the active document's
/// Data Merge preview showing the record it showed.
#[test]
fn file_info_for_another_document_keeps_the_active_preview() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "first"})).unwrap();
    crate::menus::activate(&mut app, "file.info", &Value::Null);
    app.run("file.new", json!({"title": "second"})).unwrap();
    let csv = designcraft_engine::cmd::base64_encode(b"Name\nAda\nGrace\n");
    app.run("data.source.select", json!({"bytes": csv, "name": "people.csv"})).unwrap();
    app.run("data.preview", json!({"record": 2})).unwrap();
    setup_fields(&mut app, json!({"author": "Ana Ruiz"}));
    confirm(&mut app).unwrap();
    let active = app.session.active().unwrap();
    assert_eq!((active.doc.title.as_str(), active.preview_record), ("second", Some(2)), "the preview still shows record 2");
    let first = app.session.documents().iter().find(|d| d.doc.title == "first").map(|d| d.doc.file_info.author.clone());
    assert_eq!(first.as_deref(), Some("Ana Ruiz"));
}

#[test]
fn document_setup_ok_applies_margins_bleed_and_size_in_one_step() {
    let mut app = document_setup_app("millimeters");
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.id, "documentSetup");
    assert_eq!((d.s("marginTop"), d.b("marginLinked")), ("12.7 mm".to_string(), true), "the document's margins, in its units");
    setup_fields(
        &mut app,
        json!({"marginTop": "20 mm", "marginBottom": "20 mm", "marginInside": "20 mm", "marginOutside": "20 mm", "bleedTop": "3 mm",
        "bleedBottom": "3 mm", "bleedInside": "3 mm", "bleedOutside": "3 mm", "width": "210 mm", "height": "297 mm"}),
    );
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
    let mm = designcraft_geom::units::PT_PER_MM;
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.settings.page_width - 210.0 * mm).abs() < 1e-6 && (doc.settings.bleed[2] - 3.0 * mm).abs() < 1e-6);
    assert!(doc.spreads.iter().flat_map(|s| &s.pages).all(|p| (p.margins.top - 20.0 * mm).abs() < 1e-6), "every page");
    app.run("edit.undo", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.settings.page_width - 612.0).abs() < 1e-6 && doc.settings.bleed[0] == 0.0, "one undo step");
}

#[test]
fn document_setup_reads_a_bare_number_in_the_documents_units() {
    let mut app = document_setup_app("millimeters");
    setup_fields(&mut app, json!({"bleedTop": "5", "bleedBottom": "5", "bleedInside": "5", "bleedOutside": "5", "width": "210"}));
    confirm(&mut app).unwrap();
    let mm = designcraft_geom::units::PT_PER_MM;
    let settings = &app.session.active().unwrap().doc.settings;
    assert!(settings.bleed.iter().all(|b| (b - 5.0 * mm).abs() < 1e-6), "5 mm, not 5 picas: {:?}", settings.bleed);
    assert!((settings.page_width - 210.0 * mm).abs() < 1e-6, "{}", settings.page_width);
}

#[test]
fn document_setup_keeps_each_pages_margins_unless_they_are_edited() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3, "margins": 36})).unwrap();
    app.run("layout.marginsAndColumns", json!({"pages": [1], "margins": 90})).unwrap();
    let margins =
        |app: &DesignApp| app.session.active().unwrap().doc.spreads.iter().flat_map(|s| &s.pages).map(|p| p.margins.top).collect::<Vec<_>>();
    // Only the page count changes: every page keeps its own margins.
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    setup_fields(&mut app, json!({"pages": "4"}));
    confirm(&mut app).unwrap();
    assert_eq!(margins(&app), [36.0, 90.0, 36.0, 36.0]);
    // Edited margins go to every page.
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    setup_fields(&mut app, json!({"marginTop": "1p0"}));
    confirm(&mut app).unwrap();
    assert_eq!(margins(&app), [12.0; 4]);
}

/// Document Setup's Binding is two buttons under Orientation, under Show Right-to-Left Features;
/// Right to Left binds the document right to left on OK.
#[test]
fn document_setup_binding_follows_show_right_to_left_features() {
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    let mut app = document_setup_app("points");
    app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1178.0, 900.0))
        // Document Setup's older fields have no accessible names yet; this test only needs Binding's.
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut DesignApp| {
                let key = egui::Id::unique("document_setup_binding_fonts");
                if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(key, true));
                    return;
                }
                show(app, ui.ctx());
            },
            app,
        );
    h.run_steps(3);
    assert!(h.query_by_label("Right to Left").is_none(), "hidden while the preference is off");
    h.state_mut().run("prefs.set", json!({"rtlFeatures": true})).unwrap();
    h.run_steps(3);
    assert_eq!(h.get_by_label("Left to Right").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_label("Right to Left").click();
    h.run_steps(3);
    h.get_by_label("  OK  ").click();
    h.run_steps(3);
    assert!(h.state().session.active().unwrap().doc.settings.right_to_left_binding);
    // With the preference off in an English interface, a right-to-left bound document still shows it.
    h.state_mut().run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    crate::menus::activate(h.state_mut(), "layout.documentSetup", &Value::Null);
    h.run_steps(3);
    assert_eq!(h.get_by_label("Right to Left").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
}

#[test]
fn document_setup_keeps_a_value_it_cannot_read_and_changes_nothing() {
    for (key, value) in [("width", "wide"), ("marginTop", "-"), ("pages", "0"), ("bleedTop", "x")] {
        let mut app = document_setup_app("points");
        setup_fields(&mut app, json!({key: value, "bleedInside": "9"}));
        assert!(confirm(&mut app).is_err(), "{key}");
        assert!(app.ui.dialog.is_some(), "{key}: the dialog stays open");
        assert_eq!(app.session.active().unwrap().doc.settings.bleed, [0.0; 4], "{key}: nothing changed");
    }
}

#[test]
fn document_setup_links_edges_and_adjust_layout_applies() {
    let mut app = document_setup_app("points");
    let f = app.run("frame.create", json!({"rect": [36, 36, 576, 756], "content": "text"})).unwrap();
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 900.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    // Typing in a linked margin sets all four.
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let top = labels.iter().filter(|(t, _, _)| t == "36 pt").map(|(_, r, _)| *r).next().expect("the top margin");
    click_dialog(&mut app, &ctx, screen, top.center());
    let select_all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    dialog_frame(&mut app, &ctx, screen, vec![select_all, egui::Event::Text("72 pt".into())]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(["Top", "Bottom", "Inside", "Outside"].iter().all(|e| d.s(&format!("margin{e}")) == "72 pt"), "linked: {:?}", d.fields);
    // Adjust Layout applies at once, and the frame follows the margins.
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Adjust Layout").center());
    assert!(app.ui.dialog.is_none(), "applied");
    let doc = &app.session.active().unwrap().doc;
    let b = doc.item(designcraft_doc::ItemId(f["id"].as_u64().unwrap())).unwrap().bounds();
    assert!((b.y0 - 72.0).abs() < 1e-6 && doc.page(0).unwrap().margins.outside == 72.0, "{b:?}");
}

/// The Table panel's Direction is under Show Right-to-Left Features; Right to Left puts the first
/// column on the right.
#[test]
fn table_panel_direction_follows_show_right_to_left_features() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(320.0, 1200.0)).with_accessibility_check(false).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("table_direction_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            crate::panels::table::show(app, ui);
        },
        app,
    );
    h.run_steps(3);
    assert!(h.query_by_label("Right to Left").is_none(), "hidden while the preference is off");
    h.state_mut().run("prefs.set", json!({"rtlFeatures": true})).unwrap();
    h.run_steps(3);
    h.get_by_label("Right to Left").click();
    h.run_steps(3);
    assert_eq!(h.state_mut().run("table.get", json!({})).unwrap()["options"]["direction"], "rightToLeft");
    // With the preference off in an English interface, a right-to-left table still shows it.
    h.state_mut().run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    h.run_steps(3);
    let _ = h.get_by_label("Right to Left");
}

#[test]
fn adjust_layout_dialog_opens_from_menu_and_applies_options() {
    let file_entries = crate::menus::MENUS.iter().find(|(name, _)| *name == "File").unwrap().1;
    let edit_entries = crate::menus::MENUS.iter().find(|(name, _)| *name == "Edit").unwrap().1;
    assert!(file_entries.contains(&"cmd:layout.adjust"), "File menu includes Adjust Layout");
    assert!(!edit_entries.contains(&"cmd:layout.adjust"), "Edit menu does not duplicate Adjust Layout");
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0, "margins": 36.0})).unwrap();
    let tf = app.run("frame.create", json!({"rect": [36, 36, 576, 756], "content": "text", "text": "Heading"})).unwrap();
    let sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());
    app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 7})).unwrap();
    app.run("type.char", json!({"attrs": {"size": 24.0}})).unwrap();

    crate::menus::activate(&mut app, "layout.adjust", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("adjustLayout"));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0));
    dialog_frame(&mut app, &ctx, screen, vec![]);

    setup_fields(
        &mut app,
        json!({
            "width": "306 pt",
            "height": "396 pt",
            "autoAdjustMargins": true,
            "adjustFontSize": true,
            "fontSizeLimits": true,
            "minFontSize": 14.0,
            "maxFontSize": 100.0,
        }),
    );
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());

    let doc = &app.session.active().unwrap().doc;
    let pg = doc.page(0).unwrap();
    assert!((pg.width - 306.0).abs() < 1e-6 && (pg.height - 396.0).abs() < 1e-6);
    assert!((pg.margins.top - 18.0).abs() < 1e-6 && (pg.margins.inside - 18.0).abs() < 1e-6, "{:?}", pg.margins);
    let size = doc.story(sid).unwrap().char_format_of(0).over.size;
    assert_eq!(size, Some(14.0), "24 * 0.5 clamped to minFontSize 14.0");

    // Switch to another document while the dialog is open: confirming must not overwrite the new document.
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"width": "500 pt"}));
    app.run("file.new", json!({"pages": 1, "width": 612.0, "height": 792.0})).unwrap();
    assert!(confirm(&mut app).is_err(), "confirmation rejected when active document changed");
    assert!((app.session.active().unwrap().doc.settings.page_width - 612.0).abs() < 1e-6);

    // Linking unequal margins copies Top across all four edges and disables auto-adjust.
    open_adjust_layout(&mut app);
    setup_fields(
        &mut app,
        json!({
            "autoAdjustMargins": true,
            "marginLinked": false,
            "marginTop": "72 pt",
            "marginBottom": "36 pt",
            "marginInside": "36 pt",
            "marginOutside": "36 pt",
        }),
    );
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.run_steps(4);
    let margin_link = dialog_links(&h)[0].center();
    crate::test_window::click_at(&mut h, margin_link);
    let d = h.state().app.ui.dialog.as_ref().unwrap();
    assert!(d.b("marginLinked"), "margin link toggled on");
    assert!(!d.b("autoAdjustMargins"), "linking unequal margins disables auto-adjust");
    assert_eq!(d.s("marginBottom"), "72 pt");
}

#[test]
fn adjust_layout_dialog_preserves_valid_asymmetric_margins_across_auto_adjust_toggle() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
    app.run("layout.marginsAndColumns", json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 100}})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [400, 36, 512, 200], "content": "text"})).unwrap();
    let fid = designcraft_doc::ItemId(frame["id"].as_u64().unwrap());

    open_adjust_layout(&mut app);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0));
    let mut labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for _ in 0..2 {
        labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    }

    // Enable Auto-adjust without changing the page size: inside 400 pt must not clamp to 306 pt.
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(d.b("autoAdjustMargins"));
    assert_eq!(d.s("marginInside"), "400 pt");
    assert_eq!(d.s("marginOutside"), "100 pt");

    // Disable Auto-adjust again and confirm: margins and frame stay untouched.
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!app.ui.dialog.as_ref().unwrap().b("autoAdjustMargins"));
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());

    let doc = &app.session.active().unwrap().doc;
    let m = doc.page(0).unwrap().margins;
    assert_eq!((m.top, m.bottom, m.inside, m.outside), (36.0, 36.0, 400.0, 100.0));
    let b = doc.item(fid).unwrap().bounds();
    assert!((b.x0 - 400.0).abs() < 1e-6 && (b.x1 - 512.0).abs() < 1e-6, "frame stays untouched: {b:?}");

    // Proportional scaling when page width halves keeps the valid 200 / 50 asymmetric ratio (exceeding 306 / 2).
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"width": "306 pt"}));
    labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("marginInside"), "200 pt");
    assert_eq!(d.s("marginOutside"), "50 pt");

    // Combined-fit validation still rejects explicit margins that leave no usable area.
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    setup_fields(&mut app, json!({"width": "612 pt", "marginInside": "550 pt", "marginOutside": "100 pt"}));
    let err = confirm(&mut app).unwrap_err();
    assert!(err.contains("margins must fit within the page size"), "{err}");
}

#[test]
fn adjust_layout_dialog_bleed_only_change_on_a4_preserves_custom_page_width_and_text_style() {
    let a4_w = 595.2755905511812_f64;
    let a4_h = 841.8897637795276_f64;
    for units in ["picas", "inches"] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 2, "facingPages": false, "width": a4_w, "height": a4_h, "margins": 36.0})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": units, "verticalUnits": units})).unwrap();
        app.run("layout.pageSize", json!({"pages": [1], "width": 1000.0})).unwrap();
        let tf = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "Style-driven"})).unwrap();
        let sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());

        open_adjust_layout(&mut app);
        setup_fields(&mut app, json!({"bleedTop": "9 pt", "adjustFontSize": true}));
        confirm(&mut app).unwrap();

        let doc = &app.session.active().unwrap().doc;
        assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6, "{units}: bleed updated");
        assert!((doc.settings.page_width - a4_w).abs() < 1e-9, "{units}: exact A4 width kept");
        assert!((doc.page(0).unwrap().width - 1000.0).abs() < 1e-6, "{units}: custom page 1 width kept");
        assert_eq!(doc.story(sid).unwrap().char_format_of(0).over.size, None, "{units}: style-driven text stays clean");
    }
}

#[test]
fn adjust_layout_dialog_auto_adjust_on_then_off_restores_margins_and_preserves_per_page_margins() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false, "width": 612.0, "height": 792.0, "margins": 36.0})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
    app.run("layout.marginsAndColumns", json!({"pages": [1], "margins": 90.0})).unwrap();

    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"width": "1224 pt"}));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0));
    let mut labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for _ in 0..2 {
        labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    }

    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(app.ui.dialog.as_ref().unwrap().b("autoAdjustMargins"));
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("marginInside"), "72 pt");

    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!app.ui.dialog.as_ref().unwrap().b("autoAdjustMargins"));
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("marginInside"), "36 pt", "toggling auto-adjust off restores original margins");

    confirm(&mut app).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.page(0).unwrap().margins.inside - 36.0).abs() < 1e-6);
    assert!((doc.page(1).unwrap().margins.inside - 90.0).abs() < 1e-6, "per-page margins stay independent");
}

#[test]
fn adjust_layout_dialog_previews_custom_page_zero_margins_and_allows_bleed_only_edit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false, "width": 612.0, "height": 792.0, "margins": 36.0})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
    app.run("layout.pageSize", json!({"pages": [1], "width": 1000.0})).unwrap();
    app.run("layout.marginsAndColumns", json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 300}})).unwrap();

    // Bleed-only edit must not be rejected against document default width 612 pt when page 0 is 1000 pt.
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"bleedTop": "9 pt"}));
    confirm(&mut app).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6);
    assert!((doc.page(0).unwrap().width - 1000.0).abs() < 1e-6);
    assert!((doc.page(0).unwrap().margins.inside - 400.0).abs() < 1e-6);

    // Auto-adjust preview scales page 0's margins by page 0's own width ratio and isolates unchanged axes.
    app.run("layout.marginsAndColumns", json!({"pages": [0], "margins": 36})).unwrap();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0));

    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"width": "1224 pt"}));
    let mut labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for _ in 0..2 {
        labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let preview_w = app.ui.dialog.as_ref().unwrap().m("marginInside").unwrap();
    assert!((preview_w - 44.064).abs() < 0.01, "expected 1224 / 1000 * 36 = 44.064 pt, got {preview_w}");
    assert!((app.ui.dialog.as_ref().unwrap().m("marginTop").unwrap() - 36.0).abs() < 0.01, "height axis unchanged");

    // Changing only height leaves custom page 0's horizontal margins at scale 1.0 while scaling top/bottom.
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"height": "1584 pt"}));
    labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Auto-adjust margins to page size changes").center());
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!((d.m("marginInside").unwrap() - 36.0).abs() < 0.01, "unchanged width keeps scale 1.0: {}", d.s("marginInside"));
    assert!((d.m("marginTop").unwrap() - 72.0).abs() < 0.01, "height doubled: {}", d.s("marginTop"));
}

#[test]
fn adjust_layout_dialog_validates_only_edited_dimensions_and_margins() {
    // Sub-1pt width (valid in layout.adjust) must not block a bleed-only edit.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 10.0, "height": 10.0, "margins": 0.0})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
    app.run("layout.adjust", json!({"width": 0.5})).unwrap();
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"bleedTop": "9 pt"}));
    confirm(&mut app).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.settings.page_width - 0.5).abs() < 1e-6);
    assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6);

    // Unedited margin > 10000 pt (valid in layout.adjust up to 15552 pt) must not block a bleed-only edit.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 15000.0, "height": 15000.0, "margins": 0.0})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
    app.run("layout.adjust", json!({"margins": {"top": 0.0, "bottom": 0.0, "inside": 12000.0, "outside": 0.0}})).unwrap();
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"bleedTop": "12 pt"}));
    confirm(&mut app).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.page(0).unwrap().margins.inside - 12000.0).abs() < 1e-6);
    assert!((doc.settings.bleed[0] - 12.0).abs() < 1e-6);

    // Edited out-of-range values are still rejected and keep the dialog open.
    open_adjust_layout(&mut app);
    setup_fields(&mut app, json!({"width": "0 pt"}));
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_some());
    setup_fields(&mut app, json!({"width": "15000 pt", "marginTop": "-1 pt"}));
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_some());
}

#[test]
fn adjust_layout_dialog_exposes_accessible_names_on_size_margin_and_bleed_inputs() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    for facing in [false, true] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": facing})).unwrap();
        open_adjust_layout(&mut app);
        let mut h = Harness::builder().with_size(egui::vec2(1000.0, 900.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let key = egui::Id::unique(("adjust_layout_a11y_fonts", facing));
                if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(key, true));
                    return;
                }
                show(app, ui.ctx());
            },
            app,
        );
        h.run_steps(4);
        let _ = h.get_by_role_and_label(Role::ComboBox, "Page Size:");
        for name in ["Width:", "Height:", "Top:", "Bottom:"] {
            let _ = h.get_by_role_and_label(Role::TextInput, name);
            let stem = name.trim_end_matches(':');
            let _ = h.get_by_label(&format!("Increase {stem}"));
            let _ = h.get_by_label(&format!("Decrease {stem}"));
        }
        let (side_a, side_b) = if facing { ("Inside", "Outside") } else { ("Left", "Right") };
        for side in [side_a, side_b] {
            let _ = h.get_by_role_and_label(Role::TextInput, &format!("{side}:"));
            let _ = h.get_by_label(&format!("Increase {side}"));
            let _ = h.get_by_role_and_label(Role::TextInput, side);
        }
        for edge in ["Top", "Bottom"] {
            let _ = h.get_by_role_and_label(Role::TextInput, edge);
        }
        for limit in ["Min", "Max"] {
            let _ = h.get_by_label(&format!("Increase {limit}"));
        }
    }
}

#[test]
fn cell_options_dialog_draws_and_applies_only_changed_values_to_the_chosen_edges() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"what": "table"})).unwrap();
    app.run("app.cellOptionsDialog", json!({})).unwrap();
    let ctx = dialog_context("");
    dialog_frame(&mut app, &ctx, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0)), vec![]);
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.id, "cellOptions");
    assert_eq!(d.fields["weight"], json!(1.0));
    d.fields.insert("edges".into(), json!(["top", "bottom", "left", "right"]));
    d.fields.insert("gapColor".into(), json!("[Paper]"));
    d.fields.insert("fill".into(), json!("[Black]"));
    d.fields.insert("fillTint".into(), json!(0.2));
    confirm(&mut app).unwrap();
    let st = app.session.active().unwrap();
    let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
    let gap = |r: usize, c: usize, side: usize| t.cell(r, c).unwrap().strokes[side].gap_color.clone();
    assert_eq!([gap(0, 0, 0), gap(0, 0, 1), gap(1, 1, 2), gap(1, 1, 3)], ["[Paper]"; 4].map(String::from), "outer edges");
    assert_eq!([gap(0, 0, 2), gap(0, 0, 3)], ["[None]"; 2].map(String::from), "inner edges keep theirs");
    assert!(t.cells.iter().all(|c| c.fill == "[Black]" && (c.fill_tint - 0.2).abs() < 1e-6));
    assert!(t.cells.iter().all(|c| c.strokes.iter().all(|e| e.weight == 1.0)), "unchanged values are not applied");
}

#[test]
fn cell_options_ok_edits_nothing_when_the_picked_stroke_type_is_the_cells() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    app.run("table.select", json!({"what": "table"})).unwrap();
    app.run("app.cellOptionsDialog", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.fields["seed"]["type"], json!({"kind": "solid"}));
    // The Type list picks a stroke type by name.
    d.fields.insert("type".into(), json!("solid"));
    let (undo, revision) = {
        let st = app.session.active().unwrap();
        (st.history.undo.len(), st.revision)
    };
    confirm(&mut app).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.history.undo.len(), st.revision), (undo, revision), "no edit and no undo step");
}

#[test]
fn cell_options_edge_change_reseeds_a_picked_stroke_type_that_was_the_cells() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    app.run("table.select", json!({"what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"type": "dotted", "edges": "innerHorizontal"}})).unwrap();
    app.run("app.cellOptionsDialog", json!({})).unwrap();
    let mut d = app.ui.dialog.take().unwrap();
    cell_options_edges_changed(&mut app, &mut d, &[true, true, true, true, false, false]);
    assert_eq!(d.fields["seed"]["type"], json!({"kind": "solid"}));
    // Solid picked by name for the outer edges is what they show; the inner horizontal edges
    // chosen next show their own type.
    d.fields.insert("type".into(), json!("solid"));
    cell_options_edges_changed(&mut app, &mut d, &[false, false, false, false, true, false]);
    assert_eq!(d.fields["type"], json!({"kind": "dotted"}));
}

#[test]
fn cell_options_edge_changes_reseed_every_stroke_field_and_survive_a_bad_seed() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 3, "edges": "innerHorizontal"}})).unwrap();
    app.run("app.cellOptionsDialog", json!({})).unwrap();
    let mut d = app.ui.dialog.take().unwrap();
    d.fields.insert("seed".into(), json!(5));
    let outer = [true, true, true, true, false, false];
    cell_options_edges_changed(&mut app, &mut d, &outer);
    assert_eq!((&d.fields["weight"], &d.fields["seed"]["weight"]), (&json!(1.0), &json!(1.0)));
    // A weight typed for the outer edges, then the inner horizontal edges (3 pt) chosen
    // and 1 pt typed: 1 pt differs from what those edges show, so OK applies it.
    d.fields.insert("weight".into(), json!(5.0));
    cell_options_edges_changed(&mut app, &mut d, &[false, false, false, false, true, false]);
    assert_eq!((&d.fields["weight"], &d.fields["seed"]["weight"]), (&json!(5.0), &json!(3.0)));
    d.fields.insert("weight".into(), json!(1.0));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    let st = app.session.active().unwrap();
    let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
    assert_eq!([t.cell(0, 0).unwrap().strokes[2].weight, t.cell(1, 1).unwrap().strokes[0].weight], [1.0; 2]);
}

#[test]
fn diagonal_lines_dialog_draws_and_applies_its_values_but_not_a_mixed_one() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.setCell", json!({"row": 0, "col": 0, "diagonal": {"color": "[Paper]"}})).unwrap();
    app.run("table.select", json!({"what": "table"})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    let ctx = dialog_context("");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
    // The first frame sizes the window without painting it.
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for shown in ["Line Stroke", "Weight:", "Draw:", "Diagonal In Front"] {
        visible_label(&labels, screen, shown);
    }
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.id, "diagonalLines");
    assert_eq!((&d.fields["lines"], &d.fields["color"], &d.fields["inFront"]), (&json!("none"), &Value::Null, &json!(true)));
    // The fourth line button, in the row above Line Stroke, is Crossed Diagonal Lines.
    let caption = visible_label(&labels, screen, "Line Stroke");
    let gap = ctx.global_style().spacing.item_spacing;
    let crossed = egui::pos2(caption.left() + 3.0 * (32.0 + gap.x) + 16.0, caption.top() - 10.0 - gap.y - 16.0);
    click_dialog(&mut app, &ctx, screen, crossed);
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.fields["lines"], json!("crossed"));
    d.fields.insert("inFront".into(), json!(false));
    d.fields.insert("weight".into(), json!(0.5));
    confirm(&mut app).unwrap();
    let st = app.session.active().unwrap();
    let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
    assert!(
        t.cells
            .iter()
            .all(|c| c.diagonal.lines == designcraft_doc::DiagonalLines::Crossed && !c.diagonal.in_front && c.diagonal.stroke.weight == 0.5)
    );
    let colors: Vec<_> = t.cells.iter().map(|c| c.diagonal.stroke.color.as_str()).collect();
    assert_eq!(colors, ["[Paper]", "[Black]", "[Black]", "[Black]"], "a mixed value is left as it is");
}

#[test]
fn cell_options_menu_items_need_a_table_target() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    let items = ["app.cellOptionsDialog", "app.diagonalLinesDialog"];
    for id in items {
        assert!(!crate::menus::menu_enabled(&app, id), "{id} without a table");
    }
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    for id in items {
        assert!(crate::menus::menu_enabled(&app, id), "{id} in a table");
    }
}

#[test]
fn enter_on_a_diagonal_line_button_picks_it_and_leaves_the_dialog_open() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"what": "table"})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    let ctx = dialog_context("");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    // Tab past the title bar and the first line button to Diagonal Line from Top Left to Bottom
    // Right, then press Enter.
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![key(egui::Key::Tab)]);
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    dialog_frame(&mut app, &ctx, screen, vec![key(egui::Key::Enter)]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().expect("Enter on a line button leaves the dialog open");
    assert_eq!(d.fields["lines"], json!("topLeft"));
    let st = app.session.active().unwrap();
    let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
    assert!(t.cells.iter().all(|c| c.diagonal.lines == designcraft_doc::DiagonalLines::None), "nothing is applied yet");
    // Enter with no line button focused still confirms.
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    dialog_frame(&mut app, &ctx, screen, vec![key(egui::Key::Enter)]);
    assert!(app.ui.dialog.is_none());
    let st = app.session.active().unwrap();
    let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
    assert!(t.cells.iter().all(|c| c.diagonal.lines == designcraft_doc::DiagonalLines::TopLeft));
}

/// A document holding a 2×2 table with cell (0, 0) selected; returns the table id.
fn table_document_for_diagonals(app: &mut DesignApp) -> u64 {
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    tid
}

/// The diagonal lines of the cells of table `tid` in document `doc`, row by row.
fn diagonal_lines_of(app: &DesignApp, doc: usize, tid: u64) -> Vec<designcraft_doc::DiagonalLines> {
    let st = &app.session.documents()[doc];
    let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
    t.cells.iter().map(|c| c.diagonal.lines).collect()
}

#[test]
fn diagonal_lines_dialog_applies_to_the_cells_and_document_it_opened_for() {
    use designcraft_doc::DiagonalLines::{Crossed, None as No, TopRight};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let a = table_document_for_diagonals(&mut app);
    // The selection moves to another cell while the dialog is open: OK still edits cell (0, 0).
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.run("table.select", json!({"rows": [1, 1], "cols": [1, 1]})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("lines".into(), json!("crossed"));
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
    assert_eq!(diagonal_lines_of(&app, 0, a), [Crossed, No, No, No]);
    // Another document with a table selection becomes active: OK is refused and changes neither
    // document, and the dialog stays open.
    app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    let b = table_document_for_diagonals(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("lines".into(), json!("topRight"));
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_some(), "the dialog stays open while its document is open");
    assert_eq!(diagonal_lines_of(&app, 1, b), [No; 4]);
    assert_eq!(diagonal_lines_of(&app, 0, a), [Crossed, No, No, No]);
    // Back in the first document, OK applies there.
    app.run("file.activate", json!({"index": 0})).unwrap();
    confirm(&mut app).unwrap();
    assert_eq!(diagonal_lines_of(&app, 0, a), [TopRight, No, No, No]);
    // A row is added above the target cell while the dialog is open: the document changed and the
    // saved range would name another cell, so OK is refused, nothing changes and the dialog closes.
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("lines".into(), json!("crossed"));
    app.run("table.insertRowAbove", json!({})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none(), "a dialog whose table changed closes");
    // The new row takes the formatting of the row below it.
    assert_eq!(diagonal_lines_of(&app, 0, a), [TopRight, No, TopRight, No, No, No]);
    // The first document is closed while the dialog is open: OK is refused and the dialog closes.
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("lines".into(), json!("crossed"));
    app.run("file.close", json!({"index": 0})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none(), "a dialog whose document was closed closes");
    assert_eq!(diagonal_lines_of(&app, 0, b), [No; 4]);
}

#[test]
fn diagonal_lines_dialog_is_refused_when_new_contents_reuse_the_old_address() {
    use designcraft_doc::DiagonalLines::None as No;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let tid = table_document_for_diagonals(&mut app);
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("lines".into(), json!("crossed"));
    // A row is added above the target cell, and the edit is undone: the contents the dialog
    // opened with are back, and the undo stack no longer holds them.
    app.run("table.insertRowAbove", json!({})).unwrap();
    let edited = (*app.session.active().unwrap().doc).clone();
    app.session.execute("edit.undo", &json!({})).unwrap();
    // The edited contents are written in place when nothing else holds the old contents, at the
    // address an allocation that reuses freed memory would give them. The saved cell range now
    // names the new row.
    let st = app.session.active_mut().unwrap();
    *std::sync::Arc::make_mut(&mut st.doc) = edited;
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none(), "a dialog whose table changed closes");
    assert_eq!(diagonal_lines_of(&app, 0, tid), [No; 6]);
}

#[test]
fn diagonal_lines_dialog_ok_edits_nothing_when_the_picked_stroke_type_is_the_cells() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    table_document_for_diagonals(&mut app);
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.fields["seed"]["type"], json!({"kind": "solid"}));
    // The Type list picks a stroke type by name.
    d.fields.insert("type".into(), json!("solid"));
    let (undo, revision) = {
        let st = app.session.active().unwrap();
        (st.history.undo.len(), st.revision)
    };
    confirm(&mut app).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.history.undo.len(), st.revision), (undo, revision), "no edit and no undo step");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn diagonal_lines_dialog_is_refused_after_its_document_is_reverted() {
    use designcraft_doc::DiagonalLines::None as No;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let tid = table_document_for_diagonals(&mut app);
    let dir = tempfile::tempdir().unwrap();
    app.run("file.saveAs", json!({"path": dir.path().join("diagonal.designcraft")})).unwrap();
    app.run("table.setCell", json!({"row": 1, "col": 1, "text": "unsaved"})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("lines".into(), json!("crossed"));
    app.session.execute("file.revert", &json!({})).unwrap();
    // The reverted document holds the same table; a selection in it does not let OK through.
    let story = app.session.active().unwrap().doc.stories.iter().find(|(_, s)| s.tables.contains_key(&tid)).map(|(k, _)| k.0).unwrap();
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none(), "a dialog whose document was reverted closes");
    assert_eq!(diagonal_lines_of(&app, 0, tid), [No; 4]);
}

#[test]
fn preferences_ok_saves_a_story_editor_size_that_loads_back() {
    // `ui.dialog.set` takes any value; a size that isn't finite is saved as `null`.
    let sizes = [(json!("nan"), 20.0), (json!("inf"), 20.0), (json!(null), 20.0), (json!(1e39), 36.0), (json!(3), 8.0), (json!(11), 11.0)];
    for (size, want) in sizes {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.ui.story_editor_size = 20.0;
        app.run("app.preferences", json!({})).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("storyEditorSize".into(), size);
        confirm(&mut app).unwrap();
        let saved = serde_json::to_vec(&app.ui).unwrap();
        assert_eq!(crate::UiState::from_preferences_json(&saved).unwrap().story_editor_size, want);
    }
}

#[test]
fn preferences_ok_sets_only_the_ruler_units_it_is_given() {
    // `ui.dialog.open` takes any fields, so the vertical units can be missing.
    for (vertical, want) in [(None, "inches"), (Some("points"), "points")] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("document.preferences", json!({"verticalUnits": "inches"})).unwrap();
        let mut fields = json!({"horizontalUnits": "millimeters", "bg.relativeTo": "topOfPage"});
        if let Some(vertical) = vertical {
            fields["verticalUnits"] = json!(vertical);
        }
        app.ui.dialog = Some(Dialog::new("preferences", fields));
        confirm(&mut app).unwrap();
        let units = app.run("document.preferences", json!({})).unwrap();
        assert_eq!((units["horizontalUnits"].as_str(), units["verticalUnits"].as_str()), (Some("millimeters"), Some(want)));
    }
}

#[test]
fn enter_and_escape_close_the_style_menu_not_numbering_and_section_options() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2})).unwrap();
    crate::menus::activate(&mut app, "layout.section", &Value::Null);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    for pressed in [egui::Key::Enter, egui::Key::Escape] {
        let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
        // The section's Style menu (the first of the two).
        let style = labels.iter().filter(|(t, r, c)| t.trim() == "1, 2, 3, 4…" && c.contains_rect(*r)).map(|(_, r, _)| *r).next().unwrap();
        click_dialog(&mut app, &ctx, screen, style.center());
        dialog_frame(&mut app, &ctx, screen, vec![]);
        assert!(egui::Popup::is_any_open(&ctx), "the Style menu opened");
        dialog_frame(&mut app, &ctx, screen, vec![key(pressed)]);
        dialog_frame(&mut app, &ctx, screen, vec![]);
        assert!(app.ui.dialog.is_some(), "{pressed:?} with the menu open leaves the dialog open");
        assert!(app.session.active().unwrap().doc.sections.iter().all(|s| s.start_number != Some(0)));
        if egui::Popup::is_any_open(&ctx) {
            egui::Popup::close_all(&ctx);
            dialog_frame(&mut app, &ctx, screen, vec![]);
        }
    }
    // With no menu open, Escape closes the dialog.
    dialog_frame(&mut app, &ctx, screen, vec![key(egui::Key::Escape)]);
    assert!(app.ui.dialog.is_none());
}

#[test]
fn numbering_and_section_options_keep_their_actions_in_view() {
    for language in ["en", "ar"] {
        for size in [egui::vec2(1178.0, 814.0), egui::vec2(392.0, 271.0)] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.ui.language = language.into();
            app.run("file.new", json!({"pages": 2})).unwrap();
            crate::menus::activate(&mut app, "layout.section", &Value::Null);
            let ctx = dialog_context(language);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for _ in 0..3 {
                dialog_frame(&mut app, &ctx, screen, vec![]);
            }
            let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
            let tr = |s| crate::i18n::tr(language, s);
            for expected in [tr("Numbering & Section Options…").trim_end_matches('…'), tr("OK"), tr("Cancel"), tr("Start Section")] {
                visible_label(&labels, screen, expected);
            }
            if size.x > 1000.0 {
                // Every option fits without scrolling, and choosing one then OK applies it.
                visible_label(&labels, screen, &format!("{} {}", tr("Book Name:"), tr("N/A")));
                click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, tr("Automatic Page Numbering")).center());
                let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
                click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, tr("OK")).center());
                assert!(app.ui.dialog.is_none(), "{language}: OK closes the dialog");
                let doc = &app.session.active().unwrap().doc;
                assert!(doc.sections.iter().all(|s| s.start != 0 || s.start_number.is_none()), "{language}: page 1 numbers automatically");
            }
        }
    }
}

fn select_all_key() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers { ctrl: true, command: true, ..Default::default() },
    }
}

/// The Color Picker over a new document's selected frame, a few frames in.
fn picker(fields: Value) -> (DesignApp, egui::Context, egui::Rect, u64) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", fields));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    (app, ctx, screen, id)
}

/// Types `text` one character per frame, with an idle frame after each.
fn type_slowly(app: &mut DesignApp, ctx: &egui::Context, screen: egui::Rect, text: &str) {
    for ch in text.chars() {
        dialog_frame(app, ctx, screen, vec![egui::Event::Text(ch.into())]);
        dialog_frame(app, ctx, screen, vec![]);
    }
}

fn fill(app: &DesignApp, id: u64) -> designcraft_color::Color {
    let d = &app.session.active().unwrap().doc;
    d.resolve_color(&d.item(designcraft_doc::ItemId(id)).unwrap().fill.swatch, 1.0).unwrap()
}

fn key_press(key: egui::Key) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
}

#[test]
fn the_color_picker_enter_confirms_and_escape_cancels_even_in_a_field() {
    for (key, applied) in [(egui::Key::Enter, true), (egui::Key::Escape, false)] {
        let (mut app, ctx, screen, id) = picker(json!({"target": "fill", "hex": "#ffffff"}));
        let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
        click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "ffffff").center());
        dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
        type_slowly(&mut app, &ctx, screen, "#f59019");
        dialog_frame(&mut app, &ctx, screen, vec![key_press(key)]);
        dialog_frame(&mut app, &ctx, screen, vec![]);
        assert!(app.ui.dialog.is_none(), "{key:?} closes the picker");
        let d = &app.session.active().unwrap().doc;
        let swatch = d.item(designcraft_doc::ItemId(id)).unwrap().fill.swatch.clone();
        let hex = d.resolve_color(&swatch, 1.0).map(|c| c.to_hex());
        assert_eq!(hex.as_deref() == Some("#f59019"), applied, "{key:?}: {hex:?}");
    }
}

#[test]
fn the_hex_field_keeps_typed_text_and_commits_a_valid_code() {
    let (mut app, ctx, screen, _) = picker(json!({"target": "fill", "hex": "#ffffff"}));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "ffffff").center());
    dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
    type_slowly(&mut app, &ctx, screen, "#f5");
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("hexEdit").as_str(), d.s("hex").as_str()), ("#f5", "#ffffff"), "half-typed text stays; the colour waits");
    type_slowly(&mut app, &ctx, screen, "9019");
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("hexEdit").as_str(), d.s("hex").as_str()), ("#f59019", "#f59019"), "a 7-character #rrggbb commits");
    // Invalid text is replaced by the colour when focus leaves.
    dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
    type_slowly(&mut app, &ctx, screen, "zz");
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "#:").center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "f59019");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("hex"), "#f59019");
}

#[test]
fn typed_channel_values_are_kept_while_typing() {
    let (mut app, ctx, screen, id) = picker(json!({"target": "fill", "hex": "#010203", "model": "rgb", "rgb": [1, 2, 3]}));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let r = visible_label(&labels, screen, "R:");
    click_dialog(&mut app, &ctx, screen, egui::pos2(r.min.x + 46.0, r.center().y));
    dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
    type_slowly(&mut app, &ctx, screen, "12.5");
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "12.5");
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["rgb"][1], json!(2.0));
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("hex"), "#0d0203");
    confirm(&mut app).unwrap();
    let designcraft_color::Color::Rgb { r, .. } = fill(&app, id) else { panic!("not RGB") };
    assert!((r - 12.5 / 255.0).abs() < 1e-6, "{r}");
}

#[test]
fn a_cmyk_colour_stays_cmyk_unless_rgb_values_are_typed() {
    let cmyk = json!({"target": "fill", "hex": "#ff8000", "model": "cmyk", "cmyk": [0, 50, 100, 0]});
    // Picked by hex: converted to CMYK.
    let (mut app, ctx, screen, id) = picker(cmyk.clone());
    let hex = app.ui.dialog.as_ref().unwrap().s("hex");
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, hex.trim_start_matches('#')).center());
    dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
    type_slowly(&mut app, &ctx, screen, "3366cc");
    confirm(&mut app).unwrap();
    assert!(matches!(fill(&app, id), designcraft_color::Color::Cmyk { .. }), "{:?}", fill(&app, id));
    // A typed C/M/Y/K percent is a percent: M 1 is 1 %.
    let (mut app, ctx, screen, id) = picker(cmyk.clone());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let r = visible_label(&labels, screen, "M:");
    click_dialog(&mut app, &ctx, screen, egui::pos2(r.max.x + 29.0, r.center().y));
    dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
    type_slowly(&mut app, &ctx, screen, "1");
    confirm(&mut app).unwrap();
    let designcraft_color::Color::Cmyk { c, m, y, k } = fill(&app, id) else { panic!("not CMYK") };
    assert!(c == 0.0 && (m - 0.01).abs() < 1e-6 && (y - 1.0).abs() < 1e-6 && k == 0.0, "{c} {m} {y} {k}");
    // Typed R/G/B values: RGB.
    let (mut app, ctx, screen, id) = picker(cmyk);
    let r = app.ui.dialog.as_ref().unwrap().fields["rgb"][0].as_f64().unwrap();
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let _ = r;
    let r = visible_label(&labels, screen, "R:");
    click_dialog(&mut app, &ctx, screen, egui::pos2(r.min.x + 46.0, r.center().y));
    dialog_frame(&mut app, &ctx, screen, vec![select_all_key()]);
    type_slowly(&mut app, &ctx, screen, "10");
    confirm(&mut app).unwrap();
    assert!(matches!(fill(&app, id), designcraft_color::Color::Rgb { .. }), "{:?}", fill(&app, id));
}

#[test]
fn ok_without_edits_leaves_the_fill_alone() {
    let (mut app, _, _, id) = picker(json!({"target": "fill", "hex": "#ff8000", "model": "cmyk", "cmyk": [0, 50, 100, 0]}));
    let before = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().fill.clone();
    confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().fill, before);
}

#[test]
fn dialogs_do_not_dim_the_page() {
    let (mut app, ctx, screen, _) = picker(json!({"target": "fill", "hex": "#ff8000"}));
    let time = ctx.input(|i| i.time) + 1.0 / 60.0;
    let output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(time), ..Default::default() }, |ui| show(&mut app, ui.ctx()));
    fn covers(shape: &egui::Shape, screen: egui::Rect) -> bool {
        match shape {
            egui::Shape::Rect(r) => r.rect.contains_rect(screen) && r.fill.a() > 0,
            egui::Shape::Vec(v) => v.iter().any(|s| covers(s, screen)),
            _ => false,
        }
    }
    assert!(app.ui.dialog.is_some());
    assert!(!output.shapes.iter().any(|s| covers(&s.shape, screen)), "nothing paints over the whole window");
}

fn draw(app: &mut DesignApp, ctx: &egui::Context) {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

/// A paragraph styled "Ruled Child", whose Rule Below comes from its parent "Ruled".
fn ruled_paragraph() -> (DesignApp, Value) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let rule = json!({"on": true, "weight": 3.0, "color": "[Black]", "tint": 0.5, "columnWidth": false, "offset": 4.0, "leftIndent": 6.0, "rightIndent": 2.0});
    app.run("style.paragraph.create", json!({"name": "Ruled", "para": {"ruleBelow": rule}})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Ruled Child", "basedOn": "Ruled"})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 300, 400], "content": "text", "text": "One"})).unwrap();
    app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("style.paragraph.apply", json!({"name": "Ruled Child"})).unwrap();
    (app, rule)
}

fn undo_steps(app: &DesignApp) -> usize {
    app.session.doc().map_or(0, |st| st.history.undo.len())
}

#[test]
fn paragraph_rules_dialog_shows_the_rule_and_applies_one_field() {
    let (mut app, rule) = ruled_paragraph();
    let ctx = egui::Context::default();
    app.run("app.paragraphRulesDialog", json!({"rule": "ruleBelow"})).unwrap();
    draw(&mut app, &ctx);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(d.id, "paragraphRules");
    let current = d.fields["current"].clone();
    assert_eq!(shown_rule(&d, "", "ruleBelow", &current), rule, "the inherited rule");
    assert_eq!(shown_rule(&d, "", "ruleAbove", &current)["on"], false);
    // Pick a colour, as the Color menu does.
    app.ui.dialog.as_mut().unwrap().fields.insert("ruleBelow.color".into(), json!("[Registration]"));
    draw(&mut app, &ctx);
    let before = undo_steps(&app);
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before + 1, "one undo step");
    let mut want = rule.clone();
    want["color"] = json!("[Registration]");
    assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["para"]["ruleBelow"], want);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["para"]["ruleBelow"], rule);
}

#[test]
fn paragraph_style_options_edit_one_rule_field() {
    let (mut app, rule) = ruled_paragraph();
    let ctx = egui::Context::default();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "rules", "rule": "ruleBelow"})));
    draw(&mut app, &ctx);
    let resolved = |app: &DesignApp| serde_json::to_value(app.session.doc().unwrap().doc.styles.resolve_para_style("Ruled Child").0).unwrap();
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(shown_rule(&d, "p.", "ruleBelow", &resolved(&app)), rule, "inherited from the parent style");
    app.ui.dialog.as_mut().unwrap().fields.insert("p.ruleBelow.weight".into(), json!(1.5));
    draw(&mut app, &ctx);
    let before = undo_steps(&app);
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before + 1, "one undo step");
    let mut want = rule.clone();
    want["weight"] = json!(1.5);
    assert_eq!(resolved(&app)["ruleBelow"], want);
    assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["para"]["ruleBelow"], want, "the paragraph follows its style");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(resolved(&app)["ruleBelow"], rule);
}

/// Opens Paragraph Style Options on "Ruled Child" at each of `sections`, sets `fields` and
/// clicks OK; returns the resolved attributes of the paragraph styled with it.
fn style_section_edit(sections: &[&str], fields: Value) -> Value {
    let (mut app, _) = ruled_paragraph();
    let ctx = egui::Context::default();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child"})));
    for section in sections {
        app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!(section));
        draw(&mut app, &ctx);
    }
    for (k, v) in fields.as_object().unwrap() {
        app.ui.dialog.as_mut().unwrap().fields.insert(k.clone(), v.clone());
    }
    draw(&mut app, &ctx);
    let before = undo_steps(&app);
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before + 1, "one undo step");
    let style = app.session.doc().unwrap().doc.styles.para("Ruled Child").cloned().unwrap();
    let own = serde_json::to_value(&style.para).unwrap();
    for (k, v) in fields.as_object().unwrap() {
        assert_eq!(own[k.trim_start_matches("p.")], *v, "the style sets {k}");
    }
    app.run("type.selectionAttrs", json!({})).unwrap()["para"].clone()
}

#[test]
fn paragraph_style_options_keep_and_border_sections_reach_the_styled_paragraph() {
    let para = style_section_edit(
        &["keep", "border"],
        json!({"p.keepWithNext": 2, "p.keepLinesTogether": true, "p.keepAllLines": false, "p.keepFirst": 3,
            "p.startParagraph": "nextPage", "p.borderOn": true, "p.borderWeights": [2.0, 0.0, 2.0, 0.0]}),
    );
    assert_eq!(para["keepWithNext"], 2);
    assert_eq!(para["keepLinesTogether"], true);
    assert_eq!(para["keepAllLines"], false);
    assert_eq!(para["keepFirst"], 3);
    assert_eq!(para["startParagraph"], "nextPage");
    assert_eq!(para["borderOn"], true);
    assert_eq!(para["borderWeights"], json!([2.0, 0.0, 2.0, 0.0]));
    // Fields not edited keep the resolved value.
    assert_eq!(para["keepLast"], 2);
    assert_eq!(para["ruleBelow"]["weight"], 3.0);
}

#[test]
fn paragraph_style_options_bullets_and_span_sections_reach_the_styled_paragraph() {
    let para = style_section_edit(
        &["bullets", "span"],
        json!({"p.listType": "numbers", "p.numberStyle": "upperRoman", "p.numberExpression": "^#)^t", "p.startAt": 3,
            "p.spanColumns": {"kind": "split", "columns": 3}}),
    );
    assert_eq!(para["listType"], "numbers");
    assert_eq!(para["numberStyle"], "upperRoman");
    assert_eq!(para["numberExpression"], "^#)^t");
    assert_eq!(para["startAt"], 3);
    assert_eq!(para["spanColumns"], json!({"kind": "split", "columns": 3}));
    let props: designcraft_doc::ParaProps = serde_json::from_value(para).unwrap();
    assert_eq!(props.number_label(3), "III)\t");
}

#[test]
fn paragraph_style_options_ignore_optical_margin_is_set_on_ok() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Flush"})).unwrap();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Flush", "section": "indents"})));
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("ignore_optical_margin_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    h.get_by_label("Ignore Optical Margin").click();
    h.run_steps(3);
    h.get_by_label("  OK  ").click();
    h.run_steps(3);
    let app = h.state();
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.session.doc().unwrap().doc.styles.para("Flush").unwrap().para.ignore_optical_margin, Some(true));
}

/// Show Right-to-Left Features adds Paragraph Direction to Paragraph Style Options › Indents and
/// Spacing: off, it isn't there; on, Right to Left is saved with the style and its left
/// alignment mirrored (after #1220).
#[test]
fn paragraph_style_options_direction_follows_show_right_to_left_features() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Hebrew Body"})).unwrap();
    app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Hebrew Body", "section": "indents"})));
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("paragraph_direction_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    assert!(h.query_by_label("Paragraph Direction:").is_none(), "hidden while the preference is off");
    h.state_mut().run("prefs.set", json!({"rtlFeatures": true})).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Paragraph Direction:").click();
    h.run_steps(3);
    h.get_by_label("Right to Left").click();
    h.run_steps(3);
    h.get_by_label("  OK  ").click();
    h.run_steps(3);
    let app = h.state();
    assert!(app.ui.dialog.is_none());
    let para = &app.session.doc().unwrap().doc.styles.para("Hebrew Body").unwrap().para;
    assert_eq!(para.direction, Some(designcraft_doc::TextDirection::RightToLeft));
    assert_eq!(para.align, Some(designcraft_doc::Align::Right));
    // With the preference off in an English interface, a right-to-left style still shows it.
    h.state_mut().run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    h.state_mut().ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Hebrew Body", "section": "indents"})));
    h.run_steps(3);
    let _ = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Paragraph Direction:");
}

#[test]
fn paragraph_style_options_keep_a_bad_grep_pattern_open_with_the_error() {
    let (mut app, _) = ruled_paragraph();
    let ctx = egui::Context::default();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled", "section": "general"})));
    draw(&mut app, &ctx);
    app.ui.dialog.as_mut().unwrap().fields.insert("p.grepStyles".into(), json!([{"style": "[None]", "pattern": "(?<=x"}]));
    let e = confirm(&mut app).unwrap_err();
    assert!(e.contains("bad GREP"), "{e}");
    let d = app.ui.dialog.clone().expect("the dialog stays open");
    assert_eq!((d.s("section").as_str(), d.s("status").contains("bad GREP")), ("grep", true));
    assert!(app.session.doc().unwrap().doc.styles.para("Ruled").unwrap().para.grep_styles.is_none(), "nothing saved");
    draw(&mut app, &ctx);
}

#[test]
fn paragraph_style_options_show_a_refused_rename_on_general_and_trim_a_new_name() {
    let (mut app, _) = ruled_paragraph();
    let ctx = egui::Context::default();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled", "section": "rules"})));
    draw(&mut app, &ctx);
    app.ui.dialog.as_mut().unwrap().fields.insert("rename".into(), json!("Ruled Child"));
    let e = confirm(&mut app).unwrap_err();
    let d = app.ui.dialog.clone().expect("the dialog stays open");
    assert_eq!(d.s("section"), "general", "the name field is on General");
    assert!(d.s("status").contains("already exists"), "{e}");

    app.ui.dialog.as_mut().unwrap().fields.insert("rename".into(), json!("  Fresh "));
    app.ui.dialog.as_mut().unwrap().fields.insert("x.tag".into(), json!("h3"));
    confirm(&mut app).unwrap();
    let st = &app.session.doc().unwrap().doc.styles;
    assert!(st.para("Fresh").is_some());
    assert_eq!(st.export_tag("Fresh", false).map(|t| t.tag.as_str()), Some("h3"));
}

/// A frame with two paragraphs of [Basic Paragraph]; the first has a local Word Spacing minimum.
fn two_paragraphs() -> (DesignApp, Value) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 300, 400], "content": "text", "text": "One\nTwo"})).unwrap();
    app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("type.para", json!({"attrs": {"wordSpaceMin": 0.7}})).unwrap();
    (app, r["story"].clone())
}

/// The resolved paragraph attribute `key` of the paragraph at byte `at`.
fn para_attr(app: &mut DesignApp, story: &Value, at: usize, key: &str) -> Value {
    app.run("text.select", json!({"story": story, "anchor": at, "focus": at})).unwrap();
    app.run("type.selectionAttrs", json!({})).unwrap()["para"][key].clone()
}

/// The hyphenation video (Graphd Tutorials, 0:39–1:13): the Paragraph panel menu's
/// Hyphenation… opens InDesign's Hyphenation Settings for the selected paragraphs. Preview
/// shows the slider moved to Fewer Hyphens on the page without an undo step, OK makes it one
/// step on the selected paragraph only, and Cancel puts it back.
#[test]
fn hyphenation_settings_preview_apply_and_cancel_on_the_selected_paragraph() {
    let (mut app, story) = two_paragraphs();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
    let sid = designcraft_doc::StoryId(story.as_u64().unwrap());
    let weight = |app: &DesignApp, para: usize| {
        let d = &app.session.doc().unwrap().doc;
        d.styles.resolve_para(&d.story(sid).unwrap().paras[para]).0.hyph_weight
    };
    assert!(crate::menus::menu_enabled(&app, "app.hyphenationDialog"));
    app.run("app.hyphenationDialog", json!({})).unwrap();
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(
        (d.id.as_str(), d.fields["current"]["hyphWeight"].as_f64(), d.fields["current"]["hyphenate"].as_bool()),
        ("hyphenation", Some(0.5), Some(true))
    );
    for label in [
        "Hyphenation Settings",
        "Hyphenate",
        "Words with at Least:",
        "letters",
        "Hyphen Limit:",
        "hyphens",
        "Hyphenation Zone:",
        "Better Spacing",
        "Fewer Hyphens",
        "Hyphenate Capitalized Words",
        "Hyphenate Last Word",
        "Hyphenate Across Column",
        "Preview",
    ] {
        assert!(labels.iter().any(|(t, _, _)| t == label), "{label}: {labels:?}");
    }
    // Fewer Hyphens (9 of 10) with Preview: on the page, no undo step.
    let before = undo_steps(&app);
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("hyphWeight".into(), json!(0.9));
    d.fields.insert("preview".into(), json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(weight(&app, 0), 0.9, "previewed");
    assert_eq!(undo_steps(&app), before, "a preview is no step");
    // Cancel: back as it was.
    cancel(&mut app);
    assert_eq!(weight(&app, 0), 0.5);
    // Again, and OK: one step, the selected paragraph only.
    app.run("app.hyphenationDialog", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("hyphWeight".into(), json!(0.9));
    d.fields.insert("preview".into(), json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    confirm(&mut app).unwrap();
    assert_eq!((weight(&app, 0), weight(&app, 1)), (0.9, 0.5));
    assert_eq!(undo_steps(&app), before + 1, "one undo step");
    // Paragraph Style Options › Hyphenation has the same form.
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": designcraft_doc::story::BASIC_PARAGRAPH, "section": "hyph"})));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for label in ["Hyphenation Zone:", "Better Spacing", "Fewer Hyphens", "Hyphenate Last Word", "Hyphenate Across Column"] {
        assert!(labels.iter().any(|(t, _, _)| t == label), "style options: {label}");
    }
    app.ui.dialog = None;
    app.run("edit.deselectAll", json!({})).unwrap();
    assert!(!crate::menus::menu_enabled(&app, "app.hyphenationDialog"), "no paragraph");
}

/// Hyphenate differs across the selection: it shows mixed, and the first click turns it on for
/// all. Settings the command refuses show why: a preview goes back and isn't retried until they
/// change, and OK keeps the dialog open.
/// A mixed Better Spacing ↔ Fewer Hyphens slider: a click on its middle step sets every
/// selected paragraph to it, though the knob already sat there.
#[test]
fn hyphenation_settings_mixed_slider_click_sets_the_step() {
    let (mut app, story) = two_paragraphs();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
    app.run("type.para", json!({"attrs": {"hyphWeight": 0.2}})).unwrap();
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 7})).unwrap();
    app.run("app.hyphenationDialog", json!({})).unwrap();
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let rect = |l: &str| labels.iter().find(|(t, _, _)| t == l).map(|(_, r, _)| *r).unwrap();
    let (better, fewer) = (rect("Better Spacing"), rect("Fewer Hyphens"));
    click_dialog(&mut app, &ctx, screen, egui::pos2((better.right() + fewer.left()) / 2.0, better.center().y));
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields.get("hyphWeight"), Some(&json!(0.5)));
}

#[test]
fn hyphenation_settings_mixed_checkbox_and_refused_settings() {
    let (mut app, story) = two_paragraphs();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
    app.run("type.para", json!({"attrs": {"hyphenate": false}})).unwrap();
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 7})).unwrap();
    app.run("app.hyphenationDialog", json!({})).unwrap();
    assert!(app.ui.dialog.as_ref().unwrap().fields["current"]["hyphenate"].is_null(), "mixed");
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let at = labels.iter().find(|(t, _, _)| t == "Hyphenate").map(|(_, r, _)| r.left_center() - egui::vec2(10.0, 0.0)).unwrap();
    click_dialog(&mut app, &ctx, screen, at);
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields.get("hyphenate"), Some(&json!(true)), "the first click turns it on");
    // A refused setting (as a control-channel caller could send it): no preview, the reason.
    let before = undo_steps(&app);
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("hyphWeight".into(), json!("heavy"));
    d.fields.insert("preview".into(), json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(!d.fields.contains_key(PREVIEWED) && d.fields.contains_key("status"), "{:?}", d.fields);
    assert!(app.session.doc().unwrap().interaction.is_none(), "the preview went back");
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(app.session.doc().unwrap().interaction.is_none(), "not tried again");
    // OK with it: an error, and the dialog stays open with the reason.
    assert!(confirm(&mut app).is_err());
    let d = app.ui.dialog.as_ref().expect("the dialog stays open");
    assert!(d.fields.contains_key("status"));
    assert_eq!(undo_steps(&app), before);
    // Corrected, it previews and applies.
    app.ui.dialog.as_mut().unwrap().fields.insert("hyphWeight".into(), json!(0.9));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!app.ui.dialog.as_ref().unwrap().fields.contains_key("status"));
    confirm(&mut app).unwrap();
    assert_eq!(para_attr(&mut app, &story, 0, "hyphenate"), true);
    assert_eq!(para_attr(&mut app, &story, 4, "hyphWeight"), 0.9);
}

#[test]
fn justification_dialog_applies_to_a_local_paragraph_and_cancel_changes_nothing() {
    let (mut app, story) = two_paragraphs();
    let ctx = egui::Context::default();
    assert!(crate::menus::menu_enabled(&app, "app.justificationDialog"));
    app.run("app.justificationDialog", json!({})).unwrap();
    draw(&mut app, &ctx);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(d.id, "justification");
    assert_eq!(d.fields["current"]["wordSpaceMin"], 0.7);
    assert_eq!(d.fields["current"]["wordSpaceDesired"], 1.0);
    app.ui.dialog.as_mut().unwrap().fields.insert("wordSpaceDesired".into(), json!(1.1));
    draw(&mut app, &ctx);
    let before = undo_steps(&app);
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before + 1, "one undo step");
    assert_eq!(para_attr(&mut app, &story, 0, "wordSpaceDesired"), 1.1);
    assert_eq!(para_attr(&mut app, &story, 0, "wordSpaceMin"), 0.7, "unedited fields stay");
    assert_eq!(para_attr(&mut app, &story, 4, "wordSpaceDesired"), 1.0, "only the selected paragraph");
    let style = app.session.doc().unwrap().doc.styles.resolve_para_style(designcraft_doc::story::BASIC_PARAGRAPH).0.word_space_desired;
    assert_eq!(style, 1.0, "the paragraph style keeps its value");

    // Cancel (Escape) leaves the paragraph alone.
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    app.run("app.justificationDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("wordSpaceDesired".into(), json!(1.2));
    let before = undo_steps(&app);
    let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
        events: vec![escape],
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    out.textures_delta.clear();
    assert!(app.ui.dialog.is_none(), "cancelled");
    assert_eq!(undo_steps(&app), before);
    assert_eq!(para_attr(&mut app, &story, 0, "wordSpaceDesired"), 1.1);

    app.run("edit.deselectAll", json!({})).unwrap();
    assert!(!crate::menus::menu_enabled(&app, "app.justificationDialog"), "nothing to justify");
    assert!(app.run("app.justificationDialog", json!({})).is_err());
}

#[test]
fn justification_dialog_leaves_mixed_fields_alone_and_refuses_bad_values() {
    let (mut app, story) = two_paragraphs();
    let ctx = egui::Context::default();
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 7})).unwrap();
    app.run("app.justificationDialog", json!({})).unwrap();
    draw(&mut app, &ctx);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(d.fields["current"]["wordSpaceMin"], Value::Null, "mixed shows empty");
    assert_eq!(d.fields["current"]["wordSpaceMax"], 1.33);

    // Out of range, and minimum above desired: an error, the dialog stays open, nothing changes.
    let before = undo_steps(&app);
    for (key, v) in [("wordSpaceMax", 20.0), ("glyphScaleMin", 0.2), ("letterSpaceDesired", f64::NAN)] {
        app.ui.dialog = Some(d.clone());
        app.ui.dialog.as_mut().unwrap().fields.insert(key.into(), json!(v));
        assert!(confirm(&mut app).is_err(), "{key} = {v}");
        assert!(app.ui.dialog.as_ref().is_some_and(|d| d.fields.contains_key("justifyError")), "{key}: the dialog shows why");
    }
    app.ui.dialog = Some(d.clone());
    app.ui.dialog.as_mut().unwrap().fields.insert("letterSpaceMin".into(), json!(0.1));
    assert!(confirm(&mut app).is_err(), "letter spacing minimum above desired");
    draw(&mut app, &ctx);
    assert_eq!(undo_steps(&app), before);

    app.ui.dialog = Some(d);
    app.ui.dialog.as_mut().unwrap().fields.insert("wordSpaceMax".into(), json!(1.5));
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before + 1);
    for (at, min) in [(0, 0.7), (4, 0.8)] {
        assert_eq!(para_attr(&mut app, &story, at, "wordSpaceMax"), 1.5);
        assert_eq!(para_attr(&mut app, &story, at, "wordSpaceMin"), min, "each paragraph keeps its own minimum");
    }
}

/// The Justification dialog shows Auto Leading and Single Word Justification, OK sets them on the
/// selected paragraph as one undo step, bad values keep the dialog open, and both values survive
/// saving and opening the native file and an IDML export.
#[test]
fn justification_dialog_sets_auto_leading_and_single_word_justification() {
    use egui_kittest::{Harness, kittest::Queryable};
    let (mut app, story) = two_paragraphs();
    app.run("app.justificationDialog", json!({})).unwrap();
    let d = app.ui.dialog.clone().unwrap();
    let current = d.fields["current"].clone();
    assert_eq!((current["autoLeading"].clone(), current["singleWordJustify"].clone()), (json!(1.2), json!("fullyJustified")));
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("justification_single_word_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    assert!(h.query_by_label("Auto Leading:").is_some());
    assert!(h.query_by_label("Single Word Justification:").is_some());
    use egui::accesskit::Role;
    // The dropdown shows the paragraph's Full Justify. Picking Full Justify again is no edit.
    h.get_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Full Justify")).click();
    h.run_steps(3);
    h.get_by(|n| n.role() != Role::ComboBox && n.label().as_deref() == Some("Full Justify")).click();
    h.run_steps(3);
    assert!(!h.state().ui.dialog.as_ref().unwrap().fields.contains_key("singleWordJustify"), "the paragraph's own choice is no edit");
    // Pick Align Center.
    h.get_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Full Justify")).click();
    h.run_steps(3);
    h.get_by_label("Align Center").click();
    h.run_steps(3);
    let mut app = std::mem::replace(h.state_mut(), DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()));
    drop(h);
    let ctx = egui::Context::default();
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["singleWordJustify"], "center", "the choice is the edit");

    // Out of range or not a choice: an error, the dialog stays open, nothing changes.
    let d = app.ui.dialog.clone().unwrap();
    let before = undo_steps(&app);
    let bad = [
        ("autoLeading", json!(5.01)),
        ("autoLeading", json!(-0.01)),
        ("autoLeading", json!(f64::NAN)),
        ("singleWordJustify", json!("leftJustified")),
    ];
    for (key, v) in bad {
        app.ui.dialog = Some(d.clone());
        app.ui.dialog.as_mut().unwrap().fields.insert(key.into(), v.clone());
        assert!(confirm(&mut app).is_err(), "{key} = {v}");
        assert!(app.ui.dialog.as_ref().is_some_and(|d| d.fields.contains_key("justifyError")), "{key}: the dialog shows why");
    }
    assert_eq!(undo_steps(&app), before);

    // A typed percent is stored as the whole percent the field shows, so 500.4% (shown as 500%)
    // and -0.4% (shown as 0%) are accepted.
    for (typed, stored) in [(500.4, 5.0), (-0.4, 0.0), (149.6, 1.5)] {
        assert_eq!(auto_leading_typed(typed), stored, "{typed}%");
        let mut probe = d.clone();
        probe.fields.insert("autoLeading".into(), json!(auto_leading_typed(typed)));
        assert_eq!(check_justification(&probe, "", &current), Ok(()), "{typed}%");
    }

    app.ui.dialog = Some(d);
    app.ui.dialog.as_mut().unwrap().fields.insert("autoLeading".into(), json!(1.5));
    draw(&mut app, &ctx);
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before + 1, "one undo step");
    let both = |app: &mut DesignApp, story: &Value, at| (para_attr(app, story, at, "autoLeading"), para_attr(app, story, at, "singleWordJustify"));
    assert_eq!(both(&mut app, &story, 0), (json!(1.5), json!("center")));
    assert_eq!(both(&mut app, &story, 4), (json!(1.2), json!("fullyJustified")), "only the selected paragraph");

    // Both paragraphs selected: the fields that differ show blank, and OK with no edit adds no undo step.
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 7})).unwrap();
    app.run("app.justificationDialog", json!({})).unwrap();
    draw(&mut app, &ctx);
    let current = app.ui.dialog.as_ref().unwrap().fields["current"].clone();
    assert_eq!((current["autoLeading"].clone(), current["singleWordJustify"].clone()), (Value::Null, Value::Null));
    let before = undo_steps(&app);
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before);

    // Saved and opened again, natively and through IDML.
    let native = app.run("file.serialize", json!({})).unwrap();
    app.run("file.openBytes", json!({"name": "justify.designcraft", "base64": native["base64"]})).unwrap();
    assert_eq!(both(&mut app, &story, 0), (json!(1.5), json!("center")));
    let idml = app.run("file.exportIdml", json!({})).unwrap();
    app.run("file.openBytes", json!({"name": "justify.idml", "base64": idml["base64"]})).unwrap();
    let doc = &app.session.doc().unwrap().doc;
    let sid = doc.stories.iter().find(|(_, s)| s.text == "One\nTwo").map(|(id, _)| *id).expect("the story comes back");
    let story = serde_json::to_value(sid).unwrap();
    assert_eq!(both(&mut app, &story, 0), (json!(1.5), json!("center")));
    assert_eq!(both(&mut app, &story, 4), (json!(1.2), json!("fullyJustified")));
}

/// Paragraph Style Options › Justification sets Auto Leading and Single Word Justification on the
/// style, and refuses an Auto Leading out of range.
#[test]
fn paragraph_style_options_justification_sets_auto_leading_and_single_word_justification() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Headline"})).unwrap();
    let ctx = egui::Context::default();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Headline", "section": "justify"})));
    draw(&mut app, &ctx);
    app.ui.dialog.as_mut().unwrap().fields.insert("p.autoLeading".into(), json!(6.0));
    assert!(confirm(&mut app).unwrap_err().contains("Auto Leading"));
    let style = |app: &DesignApp| app.session.doc().unwrap().doc.styles.para("Headline").unwrap().para.clone();
    assert_eq!(style(&app).auto_leading, None, "nothing saved");
    app.ui.dialog.as_mut().unwrap().fields.insert("p.autoLeading".into(), json!(1.0));
    app.ui.dialog.as_mut().unwrap().fields.insert("p.singleWordJustify".into(), json!("right"));
    draw(&mut app, &ctx);
    confirm(&mut app).unwrap();
    let para = style(&app);
    assert_eq!((para.auto_leading, para.single_word_justify), (Some(1.0), Some(designcraft_doc::Align::Right)));
}

/// Paragraph Style Options › Justification fits at the normal dialog width: the spacing table
/// keeps its own narrow columns (the wide Single Word Justification menu must not stretch
/// them), so Minimum/Desired sit close together and Maximum stays in view with no horizontal
/// scrolling.
#[test]
fn paragraph_style_options_justification_fits_without_horizontal_scrolling() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Headline"})).unwrap();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Headline", "section": "justify"})));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let rect_of =
        |text: &str| labels.iter().find(|(t, _, _)| t.trim() == text).map(|(_, r, _)| *r).unwrap_or_else(|| panic!("{text} is painted: {labels:?}"));
    let (minimum, desired) = (rect_of("Minimum"), rect_of("Desired"));
    // Left edge to left edge of the two header labels. With the 130 pt Single Word menu sharing
    // the grid's column, column 1 stretches and this distance measures ~130+; with the spacing
    // table in its own grid it is ~70. The bound sits comfortably between the two.
    let gap = desired.min.x - minimum.min.x;
    assert!(gap < 100.0, "Minimum/Desired headers {gap:.1} pt apart: {minimum:?} {desired:?}");
    // The whole section stays inside the dialog: Maximum and every control label are painted
    // unclipped on screen (no horizontal scrolling needed to reach them).
    visible_label(&labels, screen, "Maximum");
    visible_label(&labels, screen, "Single Word Justification:");
    visible_label(&labels, screen, "Composer:");
    visible_label(&labels, screen, "Insert Kashidas:");
    visible_label(&labels, screen, "Korean Line Breaks:");
}

fn command_app(id: &str, fields: Value) -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.dialog = Some(Dialog::new(&format!("cmd:{id}"), fields));
    app
}

#[test]
fn generic_new_document_preserves_typed_values_and_text_entry() {
    for pages in [json!(2), json!(" 2 ")] {
        let mut app = command_app(
            "file.new",
            json!({
                "preset": "A4", "pages": pages, "facingPages": false, "gutter": 0,
                "margins": {"top": 10, "bottom": 20, "inside": 30, "outside": 40},
                "title": "  ", "status": "internal", "primaryTextFrame": true
            }),
        );
        confirm(&mut app).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.page_count(), 2);
        assert!(!doc.settings.facing_pages);
        assert!(doc.title.starts_with("Untitled-"));
        for page in doc.spreads.iter().flat_map(|s| &s.pages) {
            assert!((page.width - 595.2755905511812).abs() < 0.01);
            assert!((page.height - 841.8897637795277).abs() < 0.01);
            assert_eq!(page.columns.gutter, 0.0);
            assert_eq!(page.margins.top, 10.0);
            assert_eq!(page.margins.outside, 40.0);
        }
        // `primaryTextFrame` is documented since #776, so the dialog passes it on (`status` isn't).
        assert!(doc.spreads.iter().any(|s| !s.items.is_empty()), "documented fields reach the command");
        assert!(app.ui.dialog.is_none());
    }
}

#[test]
fn numbering_commands_document_their_fields() {
    let names = |id: &str| command_fields(designcraft_engine::find_command(id).unwrap().params).into_iter().map(|f| f.key).collect::<Vec<_>>();
    assert_eq!(names("layout.section"), ["page", "startNumber", "style", "prefix", "includePrefix", "marker", "remove"]);
    assert_eq!(names("layout.chapterNumbering"), ["style", "start", "source"]);
}

#[test]
fn generic_command_preserves_array_geometry() {
    let mut app = command_app("file.new", json!({}));
    confirm(&mut app).unwrap();
    app.ui.dialog = Some(Dialog::new("cmd:frame.create", json!({"rect": [10, 20, 110, 220]})));
    confirm(&mut app).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let item = doc.spreads.iter().flat_map(|s| &s.items).next().unwrap();
    assert_eq!(item.bounds(), designcraft_geom::Rect::new(10.0, 20.0, 110.0, 220.0));
}

#[test]
fn generic_explicit_null_uses_the_commands_existing_semantics() {
    // file.new accepts null width by using the selected preset's width.
    for width in [Value::Null, json!("null")] {
        let mut app = command_app("file.new", json!({"preset": "A4", "width": width, "title": "  Sample layout  "}));
        confirm(&mut app).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.title, "Sample layout");
        assert!((doc.settings.page_width - 595.2755905511812).abs() < 0.01);
    }
}

#[test]
fn generic_invalid_number_retains_dialog_without_creating_document() {
    let mut app = command_app("file.new", json!({"width": 0}));
    assert!(confirm(&mut app).is_err());
    assert!(app.session.active().is_none());
    let dialog = app.ui.dialog.as_ref().unwrap();
    assert_eq!(dialog.fields["width"], 0);
    assert!(dialog.fields["status"].as_str().unwrap().contains("page size out of range"));
}

#[test]
fn style_options_preview_choice_is_remembered_on_reopen() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name":"Tutorial","chars":{"size":10}})).unwrap();
    open_style_options(&mut app, true, "Tutorial");
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("style_preview_remember_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    h.get_by_label("Preview").click();
    h.run_steps(3);
    cancel(h.state_mut());
    open_style_options(h.state_mut(), true, "Tutorial");
    assert!(h.state().ui.dialog.as_ref().unwrap().b("preview"), "Preview stays checked on reopen");
}

#[test]
fn style_options_preview_updates_all_uses_cancels_and_commits_once() {
    use egui_kittest::{Harness, kittest::Queryable};
    for paragraph in [true, false] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect":[36,36,300,300],"content":"text","text":"First\nSecond"})).unwrap();
        app.run("text.select", json!({"story":f["story"],"anchor":0,"focus":12})).unwrap();
        let kind = if paragraph { "paragraph" } else { "character" };
        app.run(&format!("style.{kind}.create"), json!({"name":"Tutorial","chars":{"size":10}})).unwrap();
        app.run(&format!("style.{kind}.apply"), json!({"name":"Tutorial"})).unwrap();
        let before = app.session.doc().unwrap().doc.clone();
        let undo = app.session.doc().unwrap().history.undo.len();
        let journal = app.session.journal.len();
        open_style_options(&mut app, paragraph, "Tutorial");
        let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let key = egui::Id::unique("style_preview_test_fonts");
                if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(key, true));
                    return;
                }
                show(app, ui.ctx());
            },
            app,
        );
        h.run_steps(3);
        h.get_by_label("Preview").click();
        h.run_steps(3);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("c.size".into(), json!(18));
        h.run_steps(3);
        let app = h.state_mut();
        assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["size"], 18.0);
        assert_eq!(app.session.doc().unwrap().history.undo.len(), undo);
        assert_eq!(app.session.journal.len(), journal);
        // Repeated previews replace each other, never accumulate undo entries.
        app.ui.dialog.as_mut().unwrap().fields.insert("c.size".into(), json!(20));
        h.run_steps(3);
        assert_eq!(h.state_mut().run("type.selectionAttrs", json!({})).unwrap()["chars"]["size"], 20.0);
        h.get_by_label("Preview").click();
        h.run_steps(3);
        assert_eq!(h.state().session.doc().unwrap().doc, before);
        h.get_by_label("Preview").click();
        h.run_steps(3);
        cancel(h.state_mut());
        assert_eq!(h.state().session.doc().unwrap().doc, before);
        assert_eq!(h.state().session.doc().unwrap().history.undo.len(), undo);
        open_style_options(h.state_mut(), paragraph, "Tutorial");
        let d = h.state_mut().ui.dialog.as_mut().unwrap();
        d.fields.insert("preview".into(), json!(true));
        d.fields.insert("c.size".into(), json!(24));
        h.run_steps(3);
        confirm(h.state_mut()).unwrap();
        assert_eq!(h.state().session.doc().unwrap().history.undo.len(), undo + 1);
        // Both paragraphs/character runs still use the globally edited definition.
        for pos in [0, 6] {
            h.state_mut().run("text.select", json!({"story":f["story"],"anchor":pos,"focus":pos+1})).unwrap();
            assert_eq!(h.state_mut().run("type.selectionAttrs", json!({})).unwrap()["chars"]["size"], 24.0);
        }
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.doc().unwrap().doc, before);
    }
}

#[test]
fn style_preview_refuses_justification_spacing_ok_would_refuse() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    let mut d = Dialog::new("paragraphStyleOptions", json!({"name": designcraft_doc::BASIC_PARAGRAPH, "preview": true, "p.wordSpaceDesired": 1.1}));
    style_options_preview(&mut app, &mut d);
    assert_ne!(app.session.doc().unwrap().doc, before, "a valid value previews");
    // Minimum above Desired: the page goes back and the dialog says why.
    d.fields.insert("p.wordSpaceMin".into(), json!(1.5));
    style_options_preview(&mut app, &mut d);
    assert_eq!(app.session.doc().unwrap().doc, before);
    assert!(d.s("status").contains("Word Spacing"), "{:?}", d.fields.get("status"));
    assert!(app.session.doc().unwrap().interaction.is_none());
}

#[test]
fn invalid_style_preview_leaves_the_starting_document_and_can_be_cancelled() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.character.create", json!({"name":"Emphasis"})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    let mut d = Dialog::new("characterStyleOptions", json!({"name":"Emphasis","preview":true,"basedOn":"Emphasis"}));
    style_options_preview(&mut app, &mut d);
    assert!(d.fields.contains_key("status"));
    assert_eq!(app.session.doc().unwrap().doc, before);
    app.ui.dialog = Some(d);
    cancel(&mut app);
    assert_eq!(app.session.doc().unwrap().doc, before);
    assert!(app.session.doc().unwrap().interaction.is_none());
}

#[test]
fn style_preview_rejects_conflicting_scalar_and_nested_rule_fields_without_panicking() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    let mut dialog = Dialog::new(
        "paragraphStyleOptions",
        json!({
            "name": designcraft_doc::BASIC_PARAGRAPH, "preview": true,
            "p.ruleAbove": false, "p.ruleAbove.weight": 2
        }),
    );
    style_options_preview(&mut app, &mut dialog);
    assert!(dialog.fields.contains_key("status"));
    assert_eq!(app.session.doc().unwrap().doc, before);
    app.ui.dialog = Some(dialog);
    cancel(&mut app);
    assert!(app.session.doc().unwrap().interaction.is_none());
}

#[test]
fn text_frame_options_set_columns_baseline_and_wrap_as_indesign_does() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    // A 300 pt frame, 2 columns, 12 pt gutter (picas in the dialog).
    let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "content": "text", "text": "Hello"})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    app.run("object.textFrameOptions", json!({"ids": [id.0], "columns": 2, "gutter": 12})).unwrap();
    let opts = |app: &DesignApp| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    // Fixed Number shows each column's width: (300 - 12) / 2 = 144 pt.
    assert_eq!((d.s("columnsKind"), d.s("columnWidth"), d.s("firstBaseline")), ("fixedNumber".into(), "12p0".into(), "ascent".into()));
    for (k, v) in [
        ("columnsKind", json!("fixedWidth")),
        ("columnWidth", json!("10p0")),
        ("firstBaseline", json!("capHeight")),
        ("firstBaselineMin", json!("0p6")),
        ("balanceColumns", json!(true)),
        ("ignoreWrap", json!(true)),
    ] {
        d.fields.insert(k.into(), v);
    }
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    let o = opts(&app);
    assert_eq!(o.columns_kind, designcraft_doc::ColumnsKind::FixedWidth);
    assert_eq!((o.column_width, o.first_baseline_min, o.columns), (120.0, 6.0, 2));
    assert_eq!(o.first_baseline, designcraft_doc::FirstBaseline::CapHeight);
    assert!(o.balance_columns && o.ignore_wrap);
    // Fixed Number again: the width isn't sent.
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    assert_eq!(d.s("columnWidth"), "10p0", "Fixed Width shows its own width");
    d.fields.insert("columnsKind".into(), json!("fixedNumber"));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    assert_eq!((opts(&app).columns_kind, opts(&app).column_width), (designcraft_doc::ColumnsKind::FixedNumber, 120.0));
}

/// The frames Text Frame Options took while typing belong to the document it opened on: when
/// another document becomes active before OK, OK changes nothing there.
#[test]
fn text_frame_options_from_the_type_tool_stay_with_their_document() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let make = |app: &mut crate::DesignApp| {
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        let (id, story) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        app.run("text.select", json!({"story": story, "anchor": 2})).unwrap();
        id
    };
    let a = make(&mut app);
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    assert_eq!(d.fields.get("_targets"), Some(&json!([a])));
    d.fields.insert("columns".into(), json!(3));
    // A second document, with a caret in a frame that has the same id, becomes active.
    let b = make(&mut app);
    assert_eq!(a, b);
    app.ui.dialog = Some(d);
    let err = confirm(&mut app).unwrap_err().to_string();
    assert!(err.contains("no longer the active one"), "{err}");
    let columns = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(b)).and_then(|i| i.text_frame().map(|t| t.options.columns));
    assert_eq!(columns, Some(1), "the other document's frame is unchanged");
}

/// Revert replaces the document while Text Frame Options taken while typing stay open: OK is
/// refused, since the saved frame ids can name another frame in the reverted document.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn text_frame_options_from_the_type_tool_are_refused_after_revert() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    app.run("file.saveAs", json!({"path": dir.path().join("revert.designcraft")})).unwrap();
    let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Unsaved"})).unwrap();
    app.run("text.select", json!({"story": a["story"], "anchor": 1})).unwrap();
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    d.fields.insert("columns".into(), json!(3));
    app.run("file.revert", json!({})).unwrap();
    let b = app.run("frame.create", json!({"rect": [36, 200, 300, 300], "content": "text", "text": "After"})).unwrap();
    assert_eq!(a["id"], b["id"], "the reverted document gives a new frame the same id");
    app.ui.dialog = Some(d);
    let err = confirm(&mut app).unwrap_err().to_string();
    assert!(err.contains("no longer the active one"), "{err}");
    assert!(app.ui.dialog.is_some(), "the dialog stays open");
    let b = designcraft_doc::ItemId(b["id"].as_u64().unwrap());
    let columns = app.session.active().unwrap().doc.item(b).and_then(|i| i.text_frame().map(|t| t.options.columns));
    assert_eq!(columns, Some(1), "the new frame is unchanged");
}

#[test]
fn baseline_grid_increment_error_explains_the_positive_measure_rule() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "content": "text", "text": "Hello"})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    for increment in ["0", "-1 pt", "not a measure"] {
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(&app, &mut d);
        d.fields.insert("customGrid".into(), json!(true));
        d.fields.insert("gridIncrement".into(), json!(increment));
        app.ui.dialog = Some(d);
        let error = confirm(&mut app).unwrap_err().to_string();
        assert!(error.contains("the baseline grid increment must be a measure greater than zero"), "{increment}: {error}");
        assert!(app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.baseline_grid.is_none());
    }
}

#[test]
fn text_frame_options_set_a_custom_baseline_grid_relative_to() {
    use designcraft_doc::{FrameBaselineGrid, FrameGridRelative};
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "content": "text", "text": "Hello"})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    let grid = |app: &DesignApp| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.baseline_grid;
    let open = |app: &mut DesignApp, fields: &[(&str, Value)]| {
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(app, &mut d);
        for (k, v) in fields {
            d.fields.insert((*k).into(), v.clone());
        }
        app.ui.dialog = Some(d);
        confirm(app)
    };
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    // Turned on, the grid takes the shown start and increment (the document grid's: 3p0 and 1p0).
    open(&mut app, &[("customGrid", json!(true)), ("gridRelativeTo", json!("frame"))]).unwrap();
    assert_eq!(grid(&app), Some(FrameBaselineGrid { start: 36.0, increment: 12.0, relative_to: FrameGridRelative::TopOfFrame }));
    // The dialog shows the frame's grid; changing Relative To keeps its start and increment.
    open(&mut app, &[("gridStart", json!("0p10"))]).unwrap();
    open(&mut app, &[("gridRelativeTo", json!("inset"))]).unwrap();
    assert_eq!(grid(&app), Some(FrameBaselineGrid { start: 10.0, increment: 12.0, relative_to: FrameGridRelative::TopInset }));
    open(&mut app, &[("customGrid", json!(false))]).unwrap();
    assert_eq!(grid(&app), None);
}

/// A non-rectangular frame (an oval, or a rectangle with rounded corners) shows one Inset, the
/// distance kept from its outline, and OK sends it as one value for all four sides. A rectangle
/// keeps the four side fields.
#[test]
fn text_frame_options_set_one_inset_for_a_non_rectangular_frame() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let oval = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "shape": "ellipse", "content": "text", "text": "Hello"})).unwrap();
    let oval = designcraft_doc::ItemId(oval["id"].as_u64().unwrap());
    let rect = app.run("frame.create", json!({"rect": [36, 300, 336, 500], "content": "text", "text": "Hello"})).unwrap();
    let rect = designcraft_doc::ItemId(rect["id"].as_u64().unwrap());
    app.run("object.textFrameOptions", json!({"ids": [oval.0, rect.0], "inset": [6, 2, 3, 4]})).unwrap();
    let opts = |app: &DesignApp, id| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
    let open = |app: &mut DesignApp, id: designcraft_doc::ItemId| {
        app.run("selection.set", json!({"ids": [id.0]})).unwrap();
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(app, &mut d);
        d
    };
    // The oval shows its top inset as the one Inset.
    let d = open(&mut app, oval);
    assert!(d.b("_shaped"));
    assert_eq!(d.s("inset"), "0p6");
    // OK without edits changes nothing, and adds no undo step.
    let undo = app.session.doc().unwrap().history.undo.len();
    app.ui.dialog = Some(d);
    assert_eq!(confirm(&mut app).unwrap(), Value::Null);
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo);
    // Inset set to 1p0: all four sides take it.
    let mut d = open(&mut app, oval);
    d.fields.insert("inset".into(), json!("1p0"));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    assert_eq!(opts(&app, oval).inset, [12.0; 4]);
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
    // A value that isn't a measure is refused and the frame keeps its inset.
    let mut d = open(&mut app, oval);
    d.fields.insert("inset".into(), json!("not a measure"));
    app.ui.dialog = Some(d);
    assert!(confirm(&mut app).unwrap_err().to_string().contains("the inset is not a measure"));
    assert_eq!(opts(&app, oval).inset, [12.0; 4]);
    // A rectangle shows the four sides; with rounded corners it is not rectangular either.
    let d = open(&mut app, rect);
    assert!(!d.b("_shaped") && !d.fields.contains_key("inset"), "a rectangle shows the four sides");
    app.run("object.cornerOptions", json!({"ids": [rect.0], "shape": "rounded", "size": 12})).unwrap();
    let d = open(&mut app, rect);
    assert!(d.b("_shaped"));
    assert_eq!(d.s("inset"), "0p6");
}

/// A selection that mixes a non-rectangular frame with a rectangle shows the four sides, even with
/// the oval first, and a changed side leaves the rectangle's other sides as they were.
#[test]
fn text_frame_options_show_four_sides_for_a_mixed_selection() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let oval = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "shape": "ellipse", "content": "text", "text": "Hello"})).unwrap();
    let oval = designcraft_doc::ItemId(oval["id"].as_u64().unwrap());
    let rect = app.run("frame.create", json!({"rect": [36, 300, 336, 500], "content": "text", "text": "Hello"})).unwrap();
    let rect = designcraft_doc::ItemId(rect["id"].as_u64().unwrap());
    app.run("object.textFrameOptions", json!({"ids": [oval.0, rect.0], "inset": [6, 2, 3, 4]})).unwrap();
    let opts = |app: &DesignApp, id| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
    app.run("selection.set", json!({"ids": [oval.0, rect.0]})).unwrap();
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    assert!(!d.b("_shaped") && !d.fields.contains_key("inset"), "a mixed selection shows the four sides");
    d.fields.insert("insetTop".into(), json!("1p0"));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    assert_eq!(opts(&app, rect).inset, [12.0, 2.0, 3.0, 4.0]);
    assert_eq!(opts(&app, oval).inset, [12.0, 2.0, 3.0, 4.0]);
    // Two non-rectangular frames still show the one Inset.
    app.run("object.cornerOptions", json!({"ids": [rect.0], "shape": "rounded", "size": 12})).unwrap();
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    assert!(d.b("_shaped"));
}

/// With the Type tool, text selected through an oval and a threaded rectangle shows the four
/// sides even when the caret's frame is the oval, and a changed side leaves the rectangle's other
/// sides as they were.
#[test]
fn text_frame_options_show_four_sides_for_text_through_an_oval_and_a_rectangle() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let text = (0..40).map(|i| format!("Line {i} of the threaded story.")).collect::<Vec<_>>().join(" ");
    let oval = app.run("frame.create", json!({"rect": [36, 36, 236, 136], "shape": "ellipse", "content": "text", "text": text})).unwrap();
    let sid = oval["story"].as_u64().unwrap();
    let oval = designcraft_doc::ItemId(oval["id"].as_u64().unwrap());
    let rect = app.run("frame.create", json!({"rect": [36, 200, 336, 700], "content": "text", "text": "", "caret": false})).unwrap();
    let rect = designcraft_doc::ItemId(rect["id"].as_u64().unwrap());
    app.run("text.thread", json!({"from": oval.0, "to": rect.0})).unwrap();
    app.run("object.textFrameOptions", json!({"ids": [oval.0, rect.0], "inset": [6, 2, 3, 4]})).unwrap();
    let opts = |app: &DesignApp, id| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
    let select_through_both = |app: &mut DesignApp| {
        app.run("text.select", json!({"story": sid, "anchor": 0, "focus": text.len()})).unwrap();
        // The caret's stored frame is the oval.
        if let Some(t) = app.session.active_mut().unwrap().selection.text.as_mut() {
            t.frame = Some(oval);
        }
        assert_eq!(designcraft_engine::cmd::text_frame_options_frames(&app.session), vec![oval, rect], "the selected text runs through both frames");
    };
    select_through_both(&mut app);
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    assert!(!d.b("_shaped") && !d.fields.contains_key("inset"), "text through a rectangle shows the four sides");
    d.fields.insert("insetTop".into(), json!("1p0"));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    assert_eq!(opts(&app, rect).inset, [12.0, 2.0, 3.0, 4.0]);
    assert_eq!(opts(&app, oval).inset, [12.0, 2.0, 3.0, 4.0]);
    // An even oval does not link the sides while the rectangle's sides are uneven.
    app.run("object.textFrameOptions", json!({"ids": [oval.0], "inset": [5, 5, 5, 5]})).unwrap();
    select_through_both(&mut app);
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    assert!(!d.b("insetLinked"), "a frame with uneven sides among the targets leaves the link off");
}

/// The dialog dims Top, Left, Bottom, Right and the link for a non-rectangular frame and adds an
/// Inset field; for a rectangle it shows no Inset field and the sides stay editable.
#[test]
fn text_frame_options_dims_the_sides_for_a_non_rectangular_frame() {
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    for shaped in [true, false] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let shape = if shaped { "ellipse" } else { "rectangle" };
        let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "shape": shape, "content": "text", "text": "Hello"})).unwrap();
        app.run("selection.set", json!({"ids": [r["id"]]})).unwrap();
        app.ui.dialog = Some(Dialog::new("textFrameOptions", json!({})));
        let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let key = egui::Id::unique("text_frame_inset_test_fonts");
                if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(key, true));
                    return;
                }
                show(app, ui.ctx());
            },
            app,
        );
        h.run_steps(3);
        // The Columns and Align dropdowns carry their captions as accessible names.
        for name in ["Columns:", "Align:"] {
            let _ = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, name);
        }
        // The numeric fields and their spinners are named from the captions beside them.
        for name in ["Number", "Width", "Gutter", "Maximum", "Paragraph Spacing Limit"] {
            let _ = h.get_by_role_and_label(egui::accesskit::Role::TextInput, name);
            let _ = h.get_by_label(&format!("Increase {name}"));
        }
        for side in ["Top", "Left", "Bottom", "Right"] {
            let _ = h.get_by_role_and_label(egui::accesskit::Role::TextInput, side);
            let label = format!("Increase {side}");
            assert_eq!(h.get_by_label(&label).accesskit_node().is_disabled(), shaped, "{shape}: {side}");
        }
        assert_eq!(h.query_by_label("Inset:").is_some(), shaped, "{shape}: the Inset caption");
        assert_eq!(h.query_by_role_and_label(egui::accesskit::Role::TextInput, "Inset").is_some(), shaped, "{shape}: the Inset editor");
        assert_eq!(h.query_by_label("Increase Inset").is_some(), shaped, "{shape}: the Inset field");
        // The General tab fits in the dialog's fixed height: the buttons stay put on another tab.
        let (wrap, cancel) = (h.get_by_label("Ignore Text Wrap").rect().bottom(), h.get_by_label("Cancel").rect().top());
        assert!(wrap < cancel, "{shape}: Ignore Text Wrap ends at {wrap}, below the top of Cancel at {cancel}");
        // Every tab names its inputs (the harness checks after each settled run).
        for tab in ["Column Rules", "Baseline Options", "Auto-Size"] {
            h.get_by_label(tab).click();
            h.run();
        }
        assert_eq!(h.get_by_label("Cancel").rect().top(), cancel, "{shape}: the buttons stay put on another tab");
        h.get_by_label("General").click();
        h.run_steps(3);
        // The link toggles only for a rectangle.
        let linked = |h: &Harness<'_, DesignApp>| h.state().ui.dialog.as_ref().unwrap().b("insetLinked");
        let before = linked(&h);
        h.get_by_label("Make all settings the same").click();
        h.run_steps(3);
        assert_eq!(linked(&h) != before, !shaped, "{shape}: the link");
    }
}

/// Text Frame Options shows the insets (or a non-rectangular frame's one Inset), the gutter and
/// the other measures in the document's ruler unit, not always in picas, and reads a bare number
/// typed there in that unit (#2739).
#[test]
fn text_frame_options_follow_the_ruler_units() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    let mm = |pt: f64| format_measure(pt, Unit::Millimeters);
    for shape in ["rectangle", "ellipse"] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "millimeters", "verticalUnits": "millimeters"})).unwrap();
        let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "shape": shape, "content": "text", "text": "Hello"})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        app.run("object.textFrameOptions", json!({"ids": [id.0], "columns": 2, "gutter": 18, "inset": [9, 9, 9, 9]})).unwrap();
        app.run("selection.set", json!({"ids": [id.0]})).unwrap();
        app.ui.dialog = Some(Dialog::new("textFrameOptions", json!({})));
        let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let key = egui::Id::unique("text_frame_units_test_fonts");
                if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(key, true));
                    return;
                }
                show(app, ui.ctx());
            },
            app,
        );
        h.run_steps(3);
        let value = |h: &Harness<'_, DesignApp>, name: &str| h.get_by_role_and_label(Role::TextInput, name).value().unwrap_or_default();
        let sides: &[&str] = if shape == "ellipse" { &["Inset"] } else { &["Top", "Left", "Bottom", "Right"] };
        for side in sides {
            assert_eq!(value(&h, side), mm(9.0), "{shape}: {side}");
        }
        assert_eq!(value(&h, "Gutter"), mm(18.0), "{shape}: the gutter");
        assert_eq!(value(&h, "Paragraph Spacing Limit"), mm(0.0), "{shape}: the paragraph spacing limit");
        let width = value(&h, "Width");
        assert!(width.ends_with(" mm"), "{shape}: the column width {width:?} in millimetres");
        // Bare numbers typed in the fields are millimetres.
        let mut app = h.into_state();
        let d = app.ui.dialog.as_mut().expect("the dialog stays open");
        assert_eq!(d.unit, Unit::Millimeters, "{shape}");
        let inset_key = if shape == "ellipse" { "inset" } else { "insetTop" };
        for (k, v) in [(inset_key, "5"), ("gutter", "4"), ("firstBaselineMin", "2")] {
            d.fields.insert(k.into(), json!(v));
        }
        confirm(&mut app).unwrap();
        let o = app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
        let pt = |n: f64| Unit::Millimeters.to_pt(n);
        assert!((o.inset[0] - pt(5.0)).abs() < 1e-6, "{shape}: the inset {:?}", o.inset);
        assert!((o.gutter - pt(4.0)).abs() < 1e-6, "{shape}: the gutter {}", o.gutter);
        assert!((o.first_baseline_min - pt(2.0)).abs() < 1e-6, "{shape}: the first baseline minimum {}", o.first_baseline_min);
    }
}

#[test]
fn text_frame_options_change_only_what_was_edited() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "content": "text", "text": "Hello"})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    app.run("object.textFrameOptions", json!({"ids": [id.0], "columns": 2, "inset": [1, 2, 3, 4]})).unwrap();
    let opts = |app: &DesignApp| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
    let before = opts(&app);
    let open = |app: &mut DesignApp, fields: &[(&str, Value)]| {
        app.ui.dialog = Some(Dialog::new("textFrameOptions", json!({})));
        let mut d = app.ui.dialog.take().unwrap();
        seed_text_frame_options(app, &mut d);
        for (k, v) in fields {
            d.fields.insert((*k).into(), v.clone());
        }
        app.ui.dialog = Some(d);
        confirm(app)
    };
    // OK without edits changes nothing (no undo step either).
    assert_eq!(open(&mut app, &[]).unwrap(), Value::Null);
    assert_eq!(opts(&app), before);
    // The rule's weight is in points; unequal insets the user didn't touch stay.
    open(&mut app, &[("columnRule", json!(true)), ("columnRuleWeight", json!("6"))]).unwrap();
    let o = opts(&app);
    assert!(o.column_rule && o.column_rule_weight == 6.0, "{o:?}");
    assert_eq!((o.inset, o.columns, o.gutter), (before.inset, before.columns, before.gutter));
    // One of the rule's insets edited: the other rule settings stay.
    open(&mut app, &[("columnRuleBottomInset", json!("0p9")), ("columnRuleTint", json!("40"))]).unwrap();
    let o = opts(&app);
    assert_eq!((o.column_rule_bottom_inset, o.column_rule_top_inset, o.column_rule_offset, o.column_rule_weight), (9.0, 0.0, 0.0, 6.0));
    assert!((o.column_rule_tint - 0.4).abs() < 1e-6 && o.column_rule);
    // One inset side edited: the others keep their values.
    open(&mut app, &[("insetLeft", json!("1p0"))]).unwrap();
    assert_eq!(opts(&app).inset, [1.0, 12.0, 3.0, 4.0]);
    open(&mut app, &[("balanceColumns", json!(true))]).unwrap();
    let o = opts(&app);
    assert!(o.balance_columns && o.column_rule && o.columns == 2, "{o:?}");
    // An unknown swatch is an error and the dialog stays open.
    let e = open(&mut app, &[("columnRuleColor", json!("Mauve"))]).unwrap_err();
    assert!(e.contains("Mauve") && app.ui.dialog.is_some(), "{e}");
    assert_eq!(opts(&app).column_rule_color, designcraft_color::swatch::BLACK);
    // Each OK is one undo step.
    for _ in 0..4 {
        app.run("edit.undo", json!({})).unwrap();
    }
    assert_eq!(opts(&app), before);
}

#[test]
fn text_frame_options_link_the_insets_only_when_every_selected_frame_has_even_sides() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = |app: &mut DesignApp, rect: [u32; 4], inset: Value| {
        let r = app.run("frame.create", json!({"rect": rect, "content": "text", "text": "Hello"})).unwrap();
        let id = r["id"].as_u64().unwrap();
        app.run("object.textFrameOptions", json!({"ids": [id], "inset": inset})).unwrap();
        (designcraft_doc::ItemId(id), r["story"].clone())
    };
    let (even, _) = frame(&mut app, [36, 36, 236, 236], json!(6));
    let (uneven, uneven_story) = frame(&mut app, [300, 36, 500, 236], json!([1, 2, 3, 4]));
    let (other_even, other_even_story) = frame(&mut app, [36, 300, 236, 500], json!(9));
    let inset = |app: &DesignApp, id| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.inset;
    let seeded = |app: &DesignApp| {
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(app, &mut d);
        d
    };
    // The frame with even sides is selected first: the uneven one still turns the link off.
    app.run("selection.set", json!({"ids": [even.0, uneven.0]})).unwrap();
    let mut d = seeded(&app);
    assert_eq!(d.s("insetTop"), "0p6");
    assert!(!d.b("insetLinked"), "a selected frame with uneven sides leaves the link off");
    // Top edited while unlinked: only Top changes, and each frame keeps its other sides.
    d.fields.insert("insetTop".into(), json!("1p0"));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    assert_eq!(inset(&app, even), [12.0, 6.0, 6.0, 6.0]);
    assert_eq!(inset(&app, uneven), [12.0, 2.0, 3.0, 4.0]);
    // A frame with even sides alone keeps the link on; selected with the uneven one, the link is off.
    app.run("selection.set", json!({"ids": [other_even.0]})).unwrap();
    assert!(seeded(&app).b("insetLinked"));
    app.run("selection.set", json!({"ids": [other_even.0, uneven.0]})).unwrap();
    assert!(!seeded(&app).b("insetLinked"));
    // A caret: the frames the dialog changes decide.
    app.run("text.select", json!({"story": uneven_story, "anchor": 0, "focus": 0})).unwrap();
    assert!(!seeded(&app).b("insetLinked"));
    app.run("text.select", json!({"story": other_even_story, "anchor": 0, "focus": 0})).unwrap();
    assert!(seeded(&app).b("insetLinked"));
    // A story threaded on into the uneven frame: a caret placed in the first frame, or a caret
    // with no stored frame drawn in the first frame, changes only that frame.
    let (first, story) = frame(&mut app, [300, 300, 500, 500], json!(6));
    let (last, _) = frame(&mut app, [300, 520, 500, 700], json!([1, 2, 3, 4]));
    app.run("text.thread", json!({"from": first.0, "to": last.0})).unwrap();
    app.run("text.placeCaret", json!({"frame": first.0, "point": [310, 310]})).unwrap();
    assert!(seeded(&app).b("insetLinked"));
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    assert!(seeded(&app).b("insetLinked"));
}

#[test]
fn toc_dialog_adds_a_style_and_ok_makes_the_table_of_contents() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    crate::menus::activate(&mut app, "toc.generate", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(TOC));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in
        ["Table of Contents", "Title:", "Include Paragraph Styles:", "Other Styles:", "« Add", "Remove »", "Replace Existing Table of Contents"]
    {
        visible_label(&labels, screen, expected);
    }
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Headline").center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "« Add").center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in ["Entry Style:", "TOC Level 1", "After Entry", "Between Entry and Number:", "Level:"] {
        visible_label(&labels, screen, expected);
    }
    let undo = app.session.doc().unwrap().history.undo.len();
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "OK").center());
    assert!(app.ui.dialog.is_none());
    let d = &app.session.doc().unwrap().doc;
    let toc = d.toc.clone().unwrap();
    assert_eq!(toc.entries, vec![designcraft_doc::TocEntry::new("Headline", 1)]);
    let text = &d.story(toc.story).unwrap().text;
    assert!(text.starts_with("Contents\n") && text.contains("\nNotes on the Grid\t"), "{text}");
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo + 1);
    // Reopened, the dialog shows the table of contents and replaces it.
    crate::menus::activate(&mut app, "toc.generate", &Value::Null);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(d.b("replace"));
    assert_eq!(toc_rows(d).iter().map(|r| r.style.as_str()).collect::<Vec<_>>(), ["Headline"]);
}

#[test]
fn margins_and_columns_link_arithmetic_preview_and_one_undo_step() {
    // Adobe's "Set up a modern magazine layout" (1:41–3:04): linked margins to 0.4375 in, then
    // 5 columns with a 0.1875 in gutter, unlinked, and "*2" typed after the outside margin.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"preset": "A4", "pages": 3, "facingPages": true, "margins": 36})).unwrap();
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0)));
    open_margins_and_columns(&mut app);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    let mut labels = vec![];
    for _ in 0..3 {
        labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    for expected in
        ["Margins and Columns", "Margins", "Top:", "Bottom:", "Inside:", "Outside:", "Columns", "Number:", "Gutter:", "Adjust Layout", "Preview"]
    {
        visible_label(&labels, screen, expected);
    }
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(d.b("link"), "four equal margins open linked");
    // Linked: one margin typed is all four.
    app.ui.dialog.as_mut().unwrap().fields.insert("marginTop".into(), json!("0.4375 in"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(MARGIN_FIELDS.iter().all(|(k, _, _)| d.s(k) == "0.4375 in"), "{:?}", d.fields);
    // Preview: the page changes, with no undo step.
    let undo = app.session.doc().unwrap().history.undo.len();
    app.ui.dialog.as_mut().unwrap().fields.insert("preview".into(), json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let top = |app: &DesignApp| app.session.doc().unwrap().doc.spreads[0].pages[0].margins.top;
    assert!((top(&app) - 31.5).abs() < 1e-6, "previewed: {}", top(&app));
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo);
    // Unlinked (the link button), the outside margin alone: "*2" typed after it is worked out
    // when the field is left.
    app.ui.dialog.as_mut().unwrap().fields.insert("link".into(), json!(false));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let field = labels
        .iter()
        .filter(|(t, _, _)| t.trim() == "0.4375 in")
        .map(|(_, r, _)| *r)
        .max_by(|a, b| (a.max.x + a.max.y).total_cmp(&(b.max.x + b.max.y)))
        .unwrap();
    click_dialog(&mut app, &ctx, screen, field.center());
    dialog_frame(&mut app, &ctx, screen, vec![key(egui::Key::End), egui::Event::Text("*2".into())]);
    dialog_frame(&mut app, &ctx, screen, vec![key(egui::Key::Tab)]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert!(
        !d.s("marginOutside").contains('*') && (d.m("marginOutside").unwrap() - 63.0).abs() < 1e-6,
        "worked out on leaving the field: {}",
        d.s("marginOutside")
    );
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("link".into(), json!(false));
    for (k, v) in [("marginOutside", "0.4375 in*2"), ("columns", "5"), ("gutter", "0.1875 in"), ("target", "all")] {
        d.fields.insert(k.into(), json!(v));
    }
    dialog_frame(&mut app, &ctx, screen, vec![]);
    confirm(&mut app).unwrap();
    let pg = app.session.doc().unwrap().doc.spreads[1].pages[0].clone();
    assert_eq!((pg.margins.top, pg.margins.outside, pg.columns.count), (31.5, 63.0, 5));
    assert!((pg.columns.gutter - 13.5).abs() < 1e-6);
    assert_eq!(app.session.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
    // Cancel after a preview puts the page back.
    open_margins_and_columns(&mut app);
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("preview".into(), json!(true));
    d.fields.insert("columns".into(), json!("2"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    cancel(&mut app);
    assert_eq!(app.session.doc().unwrap().doc.spreads[1].pages[0].columns.count, 5);
}

#[test]
fn create_guides_reads_like_indesigns_and_previews() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1, "facingPages": false})).unwrap();
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0)));
    open_create_guides(&mut app);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    let mut labels = vec![];
    for _ in 0..3 {
        labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    for expected in ["Create Guides", "Rows", "Columns", "Options", "Fit Guides to:", "Margins", "Page", "Remove Existing Ruler Guides", "Preview"] {
        visible_label(&labels, screen, expected);
    }
    // Rows and Columns side by side.
    let (r, c) = (visible_label(&labels, screen, "Rows"), visible_label(&labels, screen, "Columns"));
    assert!((r.center().y - c.center().y).abs() < 2.0 && r.center().x < c.center().x);
    // Thirds, single guides, fitted to the page: clicking the Page radio.
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Page").center());
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.s("fitTo"), "page");
    d.fields.insert("rows".into(), json!("3"));
    d.fields.insert("rowGutter".into(), json!("0"));
    d.fields.insert("preview".into(), json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let guides = |app: &DesignApp| app.session.doc().unwrap().doc.spreads[0].pages[0].guides.len();
    assert_eq!(guides(&app), 2, "previewed");
    confirm(&mut app).unwrap();
    assert_eq!(guides(&app), 2, "made once");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(guides(&app), 0, "one undo step");
}

fn dialog_context(language: &str) -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx, language);
    crate::theme::apply(&ctx, &crate::theme::Tokens::for_brightness(crate::theme::Brightness::default()));
    ctx
}

fn dialog_frame(app: &mut DesignApp, ctx: &egui::Context, screen: egui::Rect, events: Vec<egui::Event>) -> Vec<(String, egui::Rect, egui::Rect)> {
    let time = ctx.input(|i| i.time) + 1.0 / 60.0;
    let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ui| {
        show(app, ui.ctx());
    });
    output.textures_delta.clear();
    fn collect(shape: &egui::Shape, clip: egui::Rect, labels: &mut Vec<(String, egui::Rect, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => labels.push((t.galley.job.text.clone(), t.visual_bounding_rect(), clip)),
            egui::Shape::Vec(shapes) => {
                for s in shapes {
                    collect(s, clip, labels);
                }
            }
            _ => {}
        }
    }
    let mut labels = Vec::new();
    for shape in output.shapes {
        collect(&shape.shape, shape.clip_rect, &mut labels);
    }
    labels
}

/// What Find/Change's Search list shows for a scope.
fn scope_label(scope: &str) -> &'static str {
    match scope {
        "story" => "Story",
        "selection" => "Selection",
        _ => "Document",
    }
}

fn visible_label(labels: &[(String, egui::Rect, egui::Rect)], screen: egui::Rect, expected: &str) -> egui::Rect {
    let (_, rect, clip) = labels.iter().find(|(text, _, _)| text.trim() == expected).unwrap_or_else(|| panic!("{expected} is painted"));
    assert!(screen.contains_rect(*rect), "{expected} must stay on screen: {rect:?}");
    assert!(clip.expand(0.5).contains_rect(*rect), "{expected} must not be clipped: {rect:?}, {clip:?}");
    *rect
}

fn click_dialog(app: &mut DesignApp, ctx: &egui::Context, screen: egui::Rect, pos: egui::Pos2) {
    for pressed in [true, false] {
        dialog_frame(
            app,
            ctx,
            screen,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ],
        );
    }
}

fn scroll_dialog(app: &mut DesignApp, ctx: &egui::Context, screen: egui::Rect, pos: egui::Pos2, delta: egui::Vec2) {
    dialog_frame(
        app,
        ctx,
        screen,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            },
        ],
    );
    // Let smooth wheel scrolling and scrollbar visibility settle before clicking.
    for _ in 0..30 {
        dialog_frame(app, ctx, screen, vec![]);
    }
}

fn scope_control(app: &mut DesignApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Outcome::Done(value) = crate::control::handle(app, ctx, &request) else { panic!("ordinary control response") };
    assert_eq!(value["ok"], true, "{value}");
    value["result"].clone()
}

fn scope_click(app: &mut DesignApp, ctx: &egui::Context, screen: egui::Rect, label: &str) {
    let labels = dialog_frame(app, ctx, screen, vec![]);
    let pos = visible_label(&labels, screen, label).center();
    click_dialog(app, ctx, screen, pos);
}

fn scope_dialog() -> (DesignApp, egui::Context, egui::Rect, designcraft_engine::doc::StoryId) {
    scope_dialog_with_selection("red red | red", 7)
}

fn scope_dialog_with_selection(text: &str, end: usize) -> (DesignApp, egui::Context, egui::Rect, designcraft_engine::doc::StoryId) {
    scope_dialog_with_tool(text, end, None)
}

fn scope_dialog_with_tool(text: &str, end: usize, tool: Option<&str>) -> (DesignApp, egui::Context, egui::Rect, designcraft_engine::doc::StoryId) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 100, 100], "content": "text", "text": text})).unwrap();
    let sid = designcraft_engine::doc::StoryId(frame["story"].as_u64().unwrap());
    let ctx = dialog_context("en");
    if let Some(tool) = tool {
        scope_control(&mut app, &ctx, "ui.tool.select", json!({"tool": tool}));
    }
    app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": end})).unwrap();
    app.run("app.findChange", json!({})).unwrap();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    for (field, value) in [("find", "red"), ("change", "unused")] {
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": field, "value": value}));
    }
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    scope_click(&mut app, &ctx, screen, "Document");
    scope_click(&mut app, &ctx, screen, "Selection");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("scope"), "selection");
    (app, ctx, screen, sid)
}

fn scope_selected(app: &DesignApp, sid: designcraft_engine::doc::StoryId, a: usize, b: usize) {
    let t = app.session.doc().unwrap().selection.text.unwrap();
    assert_eq!((t.story, t.range(), t.cell), (sid, a..b, None));
}

fn scope_state_unchanged(app: &DesignApp, before: &designcraft_engine::DocState) {
    let after = app.session.doc().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before.doc, &after.doc));
    assert_eq!(after.uid, before.uid);
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.selection, before.selection);
    assert_eq!(after.history.limit, before.history.limit);
    for (actual, expected) in [(&after.history.undo, &before.history.undo), (&after.history.redo, &before.history.redo)] {
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(expected) {
            assert_eq!(a.label, b.label);
            assert_eq!(a.selection, b.selection);
            assert!(std::sync::Arc::ptr_eq(&a.doc, &b.doc));
        }
    }
}

#[test]
fn find_scope_dialog_control_effective_noops_retain_bounds() {
    for (field, value) in [("objectMode", json!(false)), ("story", Value::Null)] {
        let (mut app, ctx, screen, sid) = scope_dialog();
        assert!(!app.ui.dialog.as_ref().unwrap().fields.contains_key(field));
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 3);
        let before = app.session.doc().unwrap().clone();
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": field, "value": value}));
        assert_eq!(app.ui.dialog.as_ref().unwrap().fields[field], value);
        scope_state_unchanged(&app, &before);
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 4, 7);
        scope_click(&mut app, &ctx, screen, "Change All");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 replacement(s) made");
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue blue | red");
        assert_eq!(app.session.doc().unwrap().history.undo.len(), before.history.undo.len() + 1);
    }
}

#[test]
fn find_scope_dialog_explicit_story_ignored_scope_preserves_grep_cursor() {
    for physical in [false, true] {
        for (text, pattern, hits, changed) in [
            ("é", "é|(?:)", vec![(0, 2)], "X"),
            ("é🙂", "é|(?:)", vec![(0, 2), (6, 6)], "X🙂X"),
            ("é🙂", "(?:)", vec![(0, 0), (2, 2), (6, 6)], "XéX🙂X"),
        ] {
            let (mut app, ctx, screen, sid) = scope_dialog_with_selection(text, 0);
            for (field, value) in [("find", json!(pattern)), ("change", json!("X")), ("story", json!(sid.0))] {
                scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": field, "value": value}));
            }
            scope_click(&mut app, &ctx, screen, "GREP");
            scope_click(&mut app, &ctx, screen, "Count");
            assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), format!("{} match(es)", hits.len()));
            for &(a, b) in &hits {
                scope_click(&mut app, &ctx, screen, "Find Next");
                assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "Found");
                scope_selected(&app, sid, a, b);
                let before = app.session.doc().unwrap().clone();
                let cur = app.ui.dialog.as_ref().unwrap().s("scope");
                let next = if cur == "selection" { "document" } else { "selection" };
                if physical {
                    scope_click(&mut app, &ctx, screen, scope_label(&cur));
                    scope_click(&mut app, &ctx, screen, scope_label(next));
                } else {
                    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "scope", "value": next}));
                }
                assert_eq!(app.ui.dialog.as_ref().unwrap().s("scope"), next);
                assert_eq!(app.ui.dialog.as_ref().unwrap().fields["story"], json!(sid.0));
                scope_state_unchanged(&app, &before);
                scope_click(&mut app, &ctx, screen, "Count");
                assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), format!("{} match(es)", hits.len()));
            }
            scope_click(&mut app, &ctx, screen, "Find Next");
            assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "No matches");
            // An ignored scope change must not revive an exhausted endpoint either.
            let before = app.session.doc().unwrap().clone();
            let cur = app.ui.dialog.as_ref().unwrap().s("scope");
            let next = if cur == "selection" { "document" } else { "selection" };
            if physical {
                scope_click(&mut app, &ctx, screen, scope_label(&cur));
                scope_click(&mut app, &ctx, screen, scope_label(next));
            } else {
                scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "scope", "value": next}));
            }
            scope_click(&mut app, &ctx, screen, "Find Next");
            assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "No matches");
            scope_state_unchanged(&app, &before);
            scope_click(&mut app, &ctx, screen, "Change All");
            assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), format!("{} replacement(s) made", hits.len()));
            assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, changed);
        }
    }
}

#[test]
fn find_scope_dialog_explicit_story_transitions_reset_cursor() {
    for remove_override in [false, true] {
        let (mut app, ctx, screen, sid) = scope_dialog_with_selection("é🙂", 0);
        let other = app.run("frame.create", json!({"rect": [180, 36, 100, 100], "content": "text", "text": "other"})).unwrap();
        app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        for (field, value) in [("find", json!("(?:)")), ("story", json!(sid.0))] {
            scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": field, "value": value}));
        }
        scope_click(&mut app, &ctx, screen, "GREP");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 0);
        let before = app.session.doc().unwrap().clone();
        let value = if remove_override { Value::Null } else { other["story"].clone() };
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "story", "value": value}));
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "story", "value": sid.0}));
        scope_state_unchanged(&app, &before);
        // Away and back still releases continuation even if no Find command intervenes.
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 0);
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 2, 2);
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "é🙂");
        let other_sid = designcraft_engine::doc::StoryId(other["story"].as_u64().unwrap());
        assert_eq!(app.session.doc().unwrap().doc.story(other_sid).unwrap().text, "other");
    }
}

#[test]
fn find_scope_dialog_control_mode_changes_release_bounds() {
    for object_mode in [false, true] {
        let (mut app, ctx, _, sid) = scope_dialog();
        if object_mode {
            scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "objectMode", "value": true}));
        }
        // Direct Session consumers share the retained domain even while Object is shown.
        let p = json!({"find": "red", "change": "blue", "scope": "selection"});
        let count = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.find", "params": p}));
        assert_eq!(count.as_array().unwrap().len(), 2);
        scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.next", "params": p}));
        scope_selected(&app, sid, 0, 3);
        let before = app.session.doc().unwrap().clone();
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "objectMode", "value": !object_mode}));
        assert_eq!(app.ui.dialog.as_ref().unwrap().b("objectMode"), !object_mode);
        scope_state_unchanged(&app, &before);
        let count = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.find", "params": p}));
        assert_eq!(count, json!([{"story": sid.0, "start": 0, "end": 3, "text": "red"}]));
        let changed = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.change", "params": p}));
        assert_eq!(changed, json!({"count": 1}));
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
    }
}

#[test]
fn find_scope_dialog_tool_replacement_releases_bounds() {
    for (tool, replacement) in [("page", "cmd:layout.pageSize"), ("rectangleFrame", "frameSize")] {
        let (mut app, ctx, screen, sid) = scope_dialog_with_tool("red red | red", 7, Some(tool));
        assert_eq!(app.session.tool_id(), tool);
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 3);
        let before = app.session.doc().unwrap().clone();
        let active = (app.session.active_index(), app.session.documents().len());
        let off = app.session.layout().xf(designcraft_engine::doc::SpreadRef::Doc(0)).translation();
        let x = off.x + before.doc.spreads[0].pages[0].x + 200.0;
        let y = off.y + 200.0;
        // The Page tool opens Page Size on a double-click (a click selects the page).
        let events = if tool == "page" {
            json!([{"kind": "doubleclick", "x": x, "y": y}])
        } else {
            json!([{"kind": "down", "x": x, "y": y}, {"kind": "up", "x": x, "y": y}])
        };
        // Real tool -> Action::Dialog -> after_engine; no injected UI request.
        scope_control(&mut app, &ctx, "ui.pointer", json!({"events": events}));
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, replacement);
        assert!(app.session.ui_requests.is_empty());
        assert_eq!((app.session.active_index(), app.session.documents().len()), active);
        scope_state_unchanged(&app, &before);
        scope_click(&mut app, &ctx, screen, "Cancel");
        assert!(app.ui.dialog.is_none());
        assert_eq!((app.session.active_index(), app.session.documents().len()), active);
        scope_state_unchanged(&app, &before);
        let p = json!({"find": "red", "change": "blue", "scope": "selection"});
        let count = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.find", "params": p}));
        assert_eq!(count, json!([{"story": sid.0, "start": 0, "end": 3, "text": "red"}]));
        scope_state_unchanged(&app, &before);
        let changed = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.change", "params": p}));
        assert_eq!(changed, json!({"count": 1}));
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
        assert_eq!(app.session.doc().unwrap().history.undo.len(), before.history.undo.len() + 1);
    }
}

#[test]
fn find_scope_dialog_tool_without_replacement_retains_bounds() {
    for tool in ["page", "rectangleFrame"] {
        let (mut app, ctx, screen, sid) = scope_dialog_with_tool("red red | red", 7, Some(tool));
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 3);
        let before = app.session.doc().unwrap().clone();
        let fields = app.ui.dialog.as_ref().unwrap().fields.clone();
        scope_control(&mut app, &ctx, "ui.pointer", json!({"events": [{"kind": "move", "x": 200, "y": 200}]}));
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "findChange");
        assert_eq!(app.ui.dialog.as_ref().unwrap().fields, fields);
        scope_state_unchanged(&app, &before);
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 4, 7);
        scope_click(&mut app, &ctx, screen, "Change All");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 replacement(s) made");
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue blue | red");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn find_scope_dialog_native_pdf_replacement_releases_bounds() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("three.pdf");
    std::fs::write(&path, crate::browser_import_tests::pdf()).unwrap();
    for dismissal in ["Cancel", "Escape", "control"] {
        let (mut app, ctx, screen, sid) = scope_dialog();
        let picked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let read = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen_pick = picked.clone();
        let seen_read = read.clone();
        let pick_path = path.to_string_lossy().to_string();
        let read_path = pick_path.clone();
        app.answer_dialogs(move |request| {
            assert_eq!(place_filter(request), Some("Graphics and text"));
            seen_pick.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            craft_dialogs::Answer::Paths(vec![pick_path.clone().into()])
        });
        app.services.read = Some(Box::new(move |path| {
            assert_eq!(path, read_path);
            seen_read.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::fs::read(path).map_err(|e| e.to_string())
        }));
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 3);
        let before = app.session.doc().unwrap().clone();
        let active = (app.session.active_index(), app.session.documents().len());
        // Exercise engine.execute -> UiRequest::Pick -> native host PDF replacement.
        scope_control(&mut app, &ctx, "engine.execute", json!({"command": "file.place", "params": {}}));
        app.settle_dialogs();
        assert_eq!(picked.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(read.load(std::sync::atomic::Ordering::SeqCst), 1);
        let dialog = app.ui.dialog.as_ref().unwrap();
        assert_eq!(dialog.id, "pdfImport");
        assert_eq!(dialog.s("path"), path.to_string_lossy());
        assert_eq!(dialog.fields["pages"], 3);
        assert_eq!(dialog.s("page"), "1");
        assert!(!dialog.b("async"));
        assert_eq!(dialog.fields["target"], json!(before.uid));
        assert!(app.session.ui_requests.is_empty());
        assert!(app.pending_pdf.is_none());
        assert_eq!((app.session.active_index(), app.session.documents().len()), active);
        scope_state_unchanged(&app, &before);
        match dismissal {
            "Cancel" => scope_click(&mut app, &ctx, screen, "Cancel"),
            "Escape" => {
                dialog_frame(
                    &mut app,
                    &ctx,
                    screen,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            "control" => {
                scope_control(&mut app, &ctx, "ui.dialog.cancel", json!({}));
            }
            _ => panic!("known dismissal"),
        }
        assert!(app.ui.dialog.is_none());
        assert!(app.pending_pdf.is_none());
        assert_eq!(picked.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(read.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!((app.session.active_index(), app.session.documents().len()), active);
        scope_state_unchanged(&app, &before);
        let p = json!({"find": "red", "change": "blue", "scope": "selection"});
        let count = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.find", "params": p}));
        assert_eq!(count, json!([{"story": sid.0, "start": 0, "end": 3, "text": "red"}]));
        scope_state_unchanged(&app, &before);
        let changed = scope_control(&mut app, &ctx, "engine.execute", json!({"command": "find.change", "params": p}));
        assert_eq!(changed, json!({"count": 1}));
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
        assert_eq!(app.session.doc().unwrap().history.undo.len(), before.history.undo.len() + 1);
    }
}

/// The first file type an open dialog offers: Place's is "Graphics and text".
fn place_filter(request: &craft_dialogs::Request) -> Option<&str> {
    let craft_dialogs::Request::File(dialog) = request else { return None };
    dialog.filters.first().map(|filter| filter.name.as_str())
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn find_scope_dialog_native_picker_cancel_retains_bounds() {
    let (mut app, ctx, screen, sid) = scope_dialog();
    let picked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = picked.clone();
    app.answer_dialogs(move |request| {
        assert_eq!(place_filter(request), Some("Graphics and text"));
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        craft_dialogs::Answer::Cancelled
    });
    let read = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen_read = read.clone();
    app.services.read = Some(Box::new(move |_| {
        seen_read.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err("canceled picker must not read".into())
    }));
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    let before = app.session.doc().unwrap().clone();
    let active = (app.session.active_index(), app.session.documents().len());
    let fields = app.ui.dialog.as_ref().unwrap().fields.clone();
    scope_control(&mut app, &ctx, "engine.execute", json!({"command": "file.place", "params": {}}));
    app.settle_dialogs();
    assert_eq!(picked.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(read.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(app.ui.dialog.as_ref().unwrap().id, "findChange");
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields, fields);
    assert_eq!((app.session.active_index(), app.session.documents().len()), active);
    scope_state_unchanged(&app, &before);
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 4, 7);
    scope_click(&mut app, &ctx, screen, "Change All");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 replacement(s) made");
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue blue | red");
    assert_eq!(app.session.doc().unwrap().history.undo.len(), before.history.undo.len() + 1);
}

#[test]
fn find_scope_dialog_exact_baseline_buttons() {
    let (mut app, ctx, screen, sid) = scope_dialog_with_selection("red red", 3);
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "1 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_click(&mut app, &ctx, screen, "Change All");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "1 replacement(s) made");
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue red");
}

#[test]
fn find_scope_dialog_grep_tab_alone_restarts_original_selection() {
    let (mut app, ctx, screen, sid) = scope_dialog();
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_click(&mut app, &ctx, screen, "GREP");
    assert!(app.ui.dialog.as_ref().unwrap().b("grep"));
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("find"), "red");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 4, 7);
    scope_click(&mut app, &ctx, screen, "Text");
    assert!(!app.ui.dialog.as_ref().unwrap().b("grep"));
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
}

#[test]
fn find_scope_dialog_buttons_retain_nonempty_hits_and_change_all() {
    let (mut app, ctx, screen, sid) = scope_dialog();
    let history = app.session.doc().unwrap().history.undo.len();
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 4, 7);
    scope_click(&mut app, &ctx, screen, "Find Next");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "No matches");
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    assert_eq!(app.session.doc().unwrap().history.undo.len(), history);
    scope_click(&mut app, &ctx, screen, "Change All");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 replacement(s) made");
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue blue | red");
    assert_eq!(app.session.doc().unwrap().history.undo.len(), history + 1);
    scope_click(&mut app, &ctx, screen, "Cancel");
    assert!(app.ui.dialog.is_none());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "red red | red");
    app.run("edit.redo", json!({})).unwrap();
    let native = app.run("file.serialize", json!({})).unwrap();
    app.run("file.openBytes", json!({"name": "scope.designcraft", "base64": native["base64"]})).unwrap();
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue blue | red");
}

fn scope_confirm_case(action: &str) {
    let (mut app, ctx, screen, sid) = scope_dialog();
    scope_click(&mut app, &ctx, screen, "Count");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
    match action {
        "OK" => scope_click(&mut app, &ctx, screen, "OK"),
        "Enter" => {
            dialog_frame(
                &mut app,
                &ctx,
                screen,
                vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
            );
        }
        "control" => {
            assert_eq!(scope_control(&mut app, &ctx, "ui.dialog.confirm", json!({}))["count"], 2);
        }
        _ => panic!("known confirmation route"),
    }
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue blue | red");
    // The closed dialog cannot leave its old seven-byte range for a later direct query.
    let matches = app.run("find.find", json!({"find": "blue", "scope": "selection"})).unwrap();
    assert_eq!(matches.as_array().unwrap().len(), 0);
}

#[test]
fn find_scope_dialog_ok_consumes_retained_bounds() {
    scope_confirm_case("OK");
}

#[test]
fn find_scope_dialog_enter_consumes_retained_bounds() {
    scope_confirm_case("Enter");
}

#[test]
fn find_scope_dialog_control_confirm_consumes_retained_bounds() {
    scope_confirm_case("control");
}

#[test]
fn find_scope_dialog_query_reselection_cancel_and_reopen() {
    let (mut app, ctx, screen, sid) = scope_dialog();
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "grep", "value": true}));
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "find", "value": "r.d"}));
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_control(&mut app, &ctx, "ui.dialog.cancel", json!({}));
    assert_eq!(app.run("find.find", json!({"find": "red", "scope": "selection"})).unwrap().as_array().unwrap().len(), 1);
    app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 7})).unwrap();
    app.run("find.next", json!({"find": "red", "scope": "selection"})).unwrap();
    scope_control(&mut app, &ctx, "ui.dialog.open", json!({"id": "findChange", "fields": {"find": "red", "scope": "selection"}}));
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "1 match(es)");
    app.run("text.select", json!({"story": sid.0, "anchor": 4, "focus": 7})).unwrap();
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 4, 7);
    app.run("app.findChange", json!({})).unwrap();
    for (field, value) in [("find", "red"), ("scope", "selection")] {
        scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": field, "value": value}));
    }
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "1 match(es)");
}

#[test]
fn find_scope_dialog_word_reselection_limits_count_and_change_buttons() {
    let (mut app, ctx, screen, sid) = scope_dialog();
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
    scope_click(&mut app, &ctx, screen, "Find Next");
    scope_selected(&app, sid, 0, 3);
    let selected = app.session.doc().unwrap().selection.clone();
    let frame = selected.text.unwrap().frame.unwrap();
    let point = {
        let st = app.session.doc().unwrap();
        let cs = app.session.cache.get(&st.doc, sid, None);
        let (fi, x, baseline, ascent, _) = designcraft_compose::caret(&cs, 1).unwrap();
        let inner = designcraft_geom::Point::new(x, baseline - ascent * 0.5);
        assert_eq!(cs.frames[fi].frame, frame);
        assert_eq!(designcraft_compose::hit(&cs, fi, inner), Some(1));
        let loc = st.doc.find(frame).unwrap();
        st.doc.parent_xf(&loc) * st.doc.text_xf(st.doc.item(frame).unwrap()) * inner
    };
    let before = app.session.doc().unwrap().doc.clone();
    let revision = app.session.doc().unwrap().revision;
    app.run("text.selectWord", json!({"frame": frame.0, "point": [point.x, point.y]})).unwrap();
    assert_eq!(app.session.doc().unwrap().selection, selected);
    assert!(app.session.doc().unwrap().revision > revision, "a new revision");
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.doc().unwrap().doc));
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "1 match(es)");
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
    scope_click(&mut app, &ctx, screen, "Change All");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "1 replacement(s) made");
    assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn find_scope_dialog_failed_native_drop_alert_releases_bounds() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("broken.designcraft");
    std::fs::write(&path, b"not a native document").unwrap();
    for dismissal in ["OK", "Escape", "control"] {
        let (mut app, ctx, screen, sid) = scope_dialog();
        scope_click(&mut app, &ctx, screen, "Count");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "2 match(es)");
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 3);
        let before = app.session.doc().unwrap().doc.clone();
        let selected = app.session.doc().unwrap().selection.clone();
        let revision = app.session.doc().unwrap().revision;
        let history = app.session.doc().unwrap().history.undo.len();
        let uid = app.session.doc().unwrap().uid;
        let error = app.open_dropped(&path.to_string_lossy()).unwrap_err();
        let alert = app.ui.dialog.as_ref().unwrap();
        assert_eq!(alert.id, "alert");
        assert_eq!(alert.s("title"), "Can't Open the File");
        assert_eq!(alert.s("message"), error);
        assert!(std::sync::Arc::ptr_eq(&before, &app.session.doc().unwrap().doc));
        assert_eq!(app.session.doc().unwrap().selection, selected);
        assert_eq!(app.session.doc().unwrap().revision, revision);
        assert_eq!(app.session.doc().unwrap().uid, uid);
        assert_eq!(app.session.doc().unwrap().history.undo.len(), history);
        match dismissal {
            "OK" => scope_click(&mut app, &ctx, screen, "OK"),
            "Escape" => {
                dialog_frame(
                    &mut app,
                    &ctx,
                    screen,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            "control" => {
                scope_control(&mut app, &ctx, "ui.dialog.cancel", json!({}));
            }
            _ => panic!("known dismissal"),
        }
        assert!(app.ui.dialog.is_none());
        let p = json!({"find": "red", "change": "blue", "scope": "selection"});
        assert_eq!(app.run("find.find", p.clone()).unwrap(), json!([{"story": sid.0, "start": 0, "end": 3, "text": "red"}]));
        assert_eq!(app.run("find.change", p).unwrap(), json!({"count": 1}));
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
        assert_eq!(app.session.doc().unwrap().history.undo.len(), history + 1);
    }
}

#[test]
fn find_scope_dialog_child_errors_and_explicit_parent() {
    let (mut app, ctx, screen, sid) = scope_dialog();
    app.run("text.select", json!({"story": sid.0, "anchor": 13, "focus": 13})).unwrap();
    app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap();
    app.run("text.insert", json!({"text": "red child", "raw": true})).unwrap();
    let child = app.session.doc().unwrap().selection.text.unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    let selection = app.session.doc().unwrap().selection.clone();
    let history = app.session.doc().unwrap().history.undo.len();
    for label in ["Count", "Find Next", "Change All"] {
        scope_click(&mut app, &ctx, screen, label);
        assert!(app.ui.dialog.as_ref().unwrap().s("status").contains("not supported"));
        assert!(std::sync::Arc::ptr_eq(&before, &app.session.doc().unwrap().doc));
        assert_eq!(app.session.doc().unwrap().selection, selection);
        assert_eq!(app.session.doc().unwrap().history.undo.len(), history);
    }
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "change", "value": "blue"}));
    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "story", "value": sid.0}));
    scope_click(&mut app, &ctx, screen, "Count");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "3 match(es)");
    scope_click(&mut app, &ctx, screen, "Change All");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "3 replacement(s) made");
    assert_eq!(app.session.doc().unwrap().doc.text_story(sid, child.cell).unwrap().text, "red child");
    assert!(app.session.doc().unwrap().doc.story(sid).unwrap().text.starts_with("blue blue | blue"));
}

#[test]
fn find_scope_dialog_error_confirmation_and_escape_release_context() {
    for escape in [false, true] {
        let (mut app, ctx, screen, sid) = scope_dialog();
        scope_click(&mut app, &ctx, screen, "Find Next");
        scope_selected(&app, sid, 0, 3);
        if escape {
            dialog_frame(
                &mut app,
                &ctx,
                screen,
                vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
            );
        } else {
            scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "find", "value": "["}));
            scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "grep", "value": true}));
            scope_click(&mut app, &ctx, screen, "OK");
        }
        assert!(app.ui.dialog.is_none());
        assert_eq!(app.session.doc().unwrap().doc.story(sid).unwrap().text, "red red | red");
        assert_eq!(app.run("find.find", json!({"find": "red", "scope": "selection"})).unwrap().as_array().unwrap().len(), 1);
    }
}

#[test]
fn find_scope_dialog_domain_and_object_changes_release_original_range() {
    for route in ["scope", "object", "menu", "command"] {
        let (mut app, ctx, screen, _) = scope_dialog();
        scope_click(&mut app, &ctx, screen, "Find Next");
        match route {
            "scope" => {
                for scope in ["story", "selection"] {
                    scope_control(&mut app, &ctx, "ui.dialog.set", json!({"field": "scope", "value": scope}));
                }
            }
            "object" => {
                scope_click(&mut app, &ctx, screen, "Object");
                scope_click(&mut app, &ctx, screen, "Text");
            }
            "menu" => crate::menus::activate(&mut app, "app.newDocumentDialog", &Value::Null),
            "command" => {
                app.run("app.newDocumentDialog", json!({})).unwrap();
            }
            _ => panic!("known reset route"),
        }
        assert_eq!(app.run("find.find", json!({"find": "red", "scope": "selection"})).unwrap().as_array().unwrap().len(), 1);
    }
}

#[test]
fn dialog_title_and_actions_fit_scaled_viewports() {
    for language in ["en", "ar"] {
        for size in [egui::vec2(1178.0, 814.0), egui::vec2(589.0, 407.0), egui::vec2(392.0, 271.0), egui::vec2(360.0, 280.0)] {
            for (command, title, ok, cancel) in
                [("app.preferences", "Preferences", "OK", "Cancel"), ("app.newDocumentDialog", "New Document", "Create", "Close")]
            {
                let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
                app.ui.language = language.into();
                app.run("file.new", json!({})).unwrap();
                app.run(command, json!({})).unwrap();
                let ctx = dialog_context(language);
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for _ in 0..3 {
                    dialog_frame(&mut app, &ctx, screen, vec![]);
                }
                let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
                for expected in [title, ok, cancel] {
                    visible_label(&labels, screen, crate::i18n::tr(language, expected));
                }
            }
        }
    }
}

#[test]
fn preferences_first_setting_switches_interface_language() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("app.preferences", json!({})).unwrap();
    let ctx = dialog_context("");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let heading = visible_label(&labels, screen, "Interface Language");
    let combo = visible_label(&labels, screen, "English");
    let scaling = visible_label(&labels, screen, "When Scaling");
    assert!(heading.bottom() <= combo.top() && combo.bottom() <= scaling.top(), "the language comes first: {heading:?} {combo:?} {scaling:?}");
    let pane = labels.iter().filter(|(_, rect, _)| rect.left() >= heading.left() - 1.0 && rect.top() < heading.top());
    assert!(pane.clone().all(|(text, _, _)| text == "Preferences"), "nothing above it: {:?}", pane.collect::<Vec<_>>());

    // Choosing a language applies it at once; the dialog stays open.
    click_dialog(&mut app, &ctx, screen, combo.center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for (_, name) in crate::i18n::LANGUAGES {
        assert!(labels.iter().any(|(text, _, _)| text == name), "{name} is listed by its own name");
    }
    let deutsch = visible_label(&labels, screen, "Deutsch").center();
    click_dialog(&mut app, &ctx, screen, deutsch);
    assert_eq!(app.ui.language, "de");
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("preferences"));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let heading = visible_label(&labels, screen, crate::i18n::tr("de", "Interface Language"));
    let combo = visible_label(&labels, screen, "Deutsch");

    // The names stay endonyms in the German interface.
    click_dialog(&mut app, &ctx, screen, combo.center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for name in ["English", "Français", "日本語", "Українська"] {
        assert!(labels.iter().any(|(text, _, _)| text == name), "{name}");
    }
    click_dialog(&mut app, &ctx, screen, heading.center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!labels.iter().any(|(text, _, _)| text == "Français"), "the list closes");

    // The control channel's command and the combo show the same setting.
    app.run("app.language", json!({"lang": "ja"})).unwrap();
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(labels.iter().any(|(text, _, _)| text == "日本語"));
    assert!(labels.iter().any(|(text, _, _)| text == crate::i18n::tr("ja", "Interface Language")));

    // Cancel puts back the language the dialog opened with; OK keeps the choice.
    let cancel_button = visible_label(&labels, screen, crate::i18n::tr("ja", "Cancel")).center();
    click_dialog(&mut app, &ctx, screen, cancel_button);
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.ui.language, "");
    app.run("app.preferences", json!({})).unwrap();
    app.run("app.language", json!({"lang": "it"})).unwrap();
    confirm(&mut app).unwrap();
    assert_eq!(app.ui.language, "it");
    app.run("app.preferences", json!({})).unwrap();
    app.run("app.language", json!({"lang": "uk"})).unwrap();
    cancel(&mut app);
    assert_eq!(app.ui.language, "it");
}

/// Preferences › Interface › Panels holds Auto-Collapse Iconic Panels, the same setting as the
/// iconic column's menu.
#[test]
fn preferences_set_auto_collapse_iconic_panels() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("app.preferences", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["autoCollapseIconicPanels"], json!(false));
    app.ui.dialog.as_mut().unwrap().fields.insert("autoCollapseIconicPanels".into(), json!(true));
    confirm(&mut app).unwrap();
    assert!(app.ui.dock_auto_collapse);
    app.run("app.preferences", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["autoCollapseIconicPanels"], json!(true));
}

#[test]
fn preferences_sidebar_scroll_keeps_selected_options_visible() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("app.preferences", json!({})).unwrap();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(589.0, 407.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let sidebar = visible_label(&labels, screen, "General").center();
    assert!(!labels.iter().any(|(text, rect, clip)| text == "File Handling" && clip.contains_rect(*rect)), "last section starts below the sidebar");
    scroll_dialog(&mut app, &ctx, screen, sidebar, egui::vec2(0.0, -600.0));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let files = visible_label(&labels, screen, "File Handling").center();
    click_dialog(&mut app, &ctx, screen, files);
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("section"), "files");
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in ["Document Recovery Data", "Save recovery data every:", "OK", "Cancel"] {
        visible_label(&labels, screen, expected);
    }
}

#[test]
fn preferences_horizontal_scroll_reaches_clipped_options() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("app.preferences", json!({})).unwrap();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 280.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let body = visible_label(&labels, screen, "When Scaling").center();
    // The last General option sits below this short viewport.
    scroll_dialog(&mut app, &ctx, screen, body, egui::vec2(0.0, -600.0));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let option = "Absolute Numbering (instead of Section Numbering)";
    let (_, rect, clip) = labels.iter().find(|(text, _, _)| text == option).unwrap();
    assert!(rect.right() > clip.right(), "rightmost option starts horizontally clipped: {rect:?}, {clip:?}");
    scroll_dialog(&mut app, &ctx, screen, body, egui::vec2(-600.0, 0.0));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in [option, "Preferences", "OK", "Cancel"] {
        visible_label(&labels, screen, expected);
    }
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, option).center());
    assert!(app.ui.dialog.as_ref().unwrap().b("absolutePageNumbers"));
}

/// Scroll the dialog body down at `at` until `text` is painted unclipped on screen.
fn scroll_to_label(app: &mut DesignApp, ctx: &egui::Context, screen: egui::Rect, at: egui::Pos2, text: &str) -> egui::Rect {
    for _ in 0..40 {
        let labels = dialog_frame(app, ctx, screen, vec![]);
        if let Some((_, rect, _)) = labels.iter().find(|(t, r, clip)| t.trim() == text && screen.contains_rect(*r) && clip.contains_rect(*r)) {
            return *rect;
        }
        scroll_dialog(app, ctx, screen, at, egui::vec2(0.0, -60.0));
    }
    panic!("{text} never scrolled into view");
}

#[test]
fn new_document_vertical_scroll_reaches_every_field_and_preset() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("app.newDocumentDialog", json!({})).unwrap();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(392.0, 271.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let body = visible_label(&labels, screen, "Width").center();
    let shown = |labels: &[(String, egui::Rect, egui::Rect)]| labels.iter().any(|(t, r, clip)| t == "Primary Text Frame" && clip.contains_rect(*r));
    assert!(!shown(&labels), "the details start vertically clipped");
    let ptf = scroll_to_label(&mut app, &ctx, screen, body, "Primary Text Frame");
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in ["New Document", "Create", "Close"] {
        visible_label(&labels, screen, expected);
    }
    click_dialog(&mut app, &ctx, screen, ptf.center());
    assert!(app.ui.dialog.as_ref().unwrap().b("primaryTextFrame"), "the caption toggles its checkbox");
    // Below the details: the preset tabs and cards.
    scroll_to_label(&mut app, &ctx, screen, body, "[Default]");
}

/// Show Right-to-Left Features adds Binding to the New Document window; Right to Left makes a
/// document whose spreads run right to left. Off, Binding isn't shown and documents are bound
/// left to right.
#[test]
fn new_document_binding_follows_show_right_to_left_features() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    app.run("app.newDocumentDialog", json!({})).unwrap();
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 1400.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!labels.iter().any(|(t, _, _)| t.trim() == "Binding"), "hidden while the preference is off");
    assert_eq!(crate::new_document::params(app.ui.dialog.as_ref().unwrap())["binding"], "leftToRight");
    app.run("prefs.set", json!({"rtlFeatures": true})).unwrap();
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Binding");
    app.ui.dialog.as_mut().unwrap().fields.insert("binding".into(), json!("rightToLeft"));
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(app.session.doc().unwrap().doc.settings.right_to_left_binding);
}

/// With the preference off, a preset or Recent card bound right to left still shows Binding in
/// the New Document window, so the binding it is about to make can be seen and changed.
#[test]
fn new_document_shows_binding_a_preset_already_binds_right_to_left() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    app.run("app.newDocumentDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("binding".into(), json!("rightToLeft"));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 1400.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Binding");
    app.ui.dialog.as_mut().unwrap().fields.insert("binding".into(), json!("leftToRight"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!labels.iter().any(|(t, _, _)| t.trim() == "Binding"), "hidden again once bound left to right");
}

#[test]
fn arabic_new_document_fields_remain_reachable_and_editable() {
    for size in [egui::vec2(392.0, 271.0), egui::vec2(360.0, 280.0), egui::vec2(1178.0, 814.0)] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "ar".into();
        app.run("app.newDocumentDialog", json!({})).unwrap();
        let fields = [("height", "66p1"), ("gutter", "1p2"), ("marginBottom", "3p3"), ("marginOutside", "3p4")];
        for (field, value) in fields {
            app.ui.dialog.as_mut().unwrap().fields.insert(field.into(), json!(value));
        }
        let ctx = dialog_context("ar");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for _ in 0..3 {
            dialog_frame(&mut app, &ctx, screen, vec![]);
        }
        // With craft-fonts' Noto Sans Arabic the rows above are taller, so at the smallest size the
        // Height field starts partly below the body's clip: scroll to it like the other fields.
        let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
        let (_, _, body) = labels.iter().find(|(text, _, _)| text.trim() == "66p1").expect("66p1 is painted");
        let height = scroll_to_label(&mut app, &ctx, screen, body.center(), "66p1");
        click_dialog(&mut app, &ctx, screen, height.center());
        dialog_frame(
            &mut app,
            &ctx,
            screen,
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers { ctrl: true, command: true, ..Default::default() },
                },
                egui::Event::Text("88p8".into()),
            ],
        );
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("height"), "88p8", "numeric fields accept edits");
        let caption = scroll_to_label(&mut app, &ctx, screen, height.center(), crate::i18n::tr("ar", "Primary Text Frame"));
        click_dialog(&mut app, &ctx, screen, caption.center());
        assert!(app.ui.dialog.as_ref().unwrap().b("primaryTextFrame"), "checkboxes remain clickable");
        for (_, value) in &fields[1..] {
            scroll_to_label(&mut app, &ctx, screen, height.center(), value);
        }
    }
}

#[test]
fn resized_dialogs_cancel_and_reopen_without_applying_edits() {
    for (command, title, field, ok, cancel) in
        [("app.preferences", "Preferences", "recoveryMinutes", "OK", "Cancel"), ("app.newDocumentDialog", "New Document", "pages", "Create", "Close")]
    {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run(command, json!({})).unwrap();
        let original = app.ui.dialog.as_ref().unwrap().fields[field].clone();
        app.ui.dialog.as_mut().unwrap().fields.insert(field.into(), json!(42));
        let ctx = dialog_context("en");
        for size in [egui::vec2(1178.0, 814.0), egui::vec2(392.0, 271.0), egui::vec2(589.0, 407.0)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for _ in 0..3 {
                dialog_frame(&mut app, &ctx, screen, vec![]);
            }
            let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
            for expected in [title, ok, cancel] {
                visible_label(&labels, screen, expected);
            }
        }
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(589.0, 407.0));
        let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
        click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, cancel).center());
        assert!(app.ui.dialog.is_none());
        assert!(app.session.active().is_none(), "cancelling must not create a document");
        app.run(command, json!({})).unwrap();
        assert_eq!(app.ui.dialog.as_ref().unwrap().fields[field], original, "cancelled edits must not survive reopening");
        for _ in 0..3 {
            dialog_frame(&mut app, &ctx, screen, vec![]);
        }
        let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
        visible_label(&labels, screen, title);
        dialog_frame(
            &mut app,
            &ctx,
            screen,
            vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        assert!(app.ui.dialog.is_none(), "Escape must also close the reopened dialog");
    }
}

#[test]
fn paragraph_style_options_tabs_section_adds_a_stop_on_its_ruler() {
    use egui_kittest::kittest::Queryable;
    let (app, _) = ruled_paragraph();
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.state_mut().app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "tabs"})));
    h.run_steps(4);
    h.get_by_label("Clear All");
    // The ruler sits below the row of alignment buttons; its strip takes the click.
    let b = h.get_by_label("Right-aligned tab").rect();
    h.get_by_label("Right-aligned tab").click();
    h.run_steps(2);
    let left = h.get_by_label("Left-aligned tab").rect();
    let at = egui::pos2(left.min.x + crate::panels::tabs::PAD + 100.0, b.max.y + 14.0);
    crate::test_window::click_at(&mut h, at);
    let d = h.state().app.ui.dialog.clone().unwrap();
    let tabs = d.fields.get("p.tabs").cloned().unwrap_or_default();
    assert_eq!(tabs.as_array().map(Vec::len), Some(1), "{tabs}");
    assert_eq!(tabs[0]["align"], "right");
    confirm(&mut h.state_mut().app).unwrap();
    let app = &mut h.state_mut().app;
    let style = app.session.execute("type.tabs.get", &json!({"style": "Ruled Child"})).unwrap();
    assert_eq!(style["tabs"], tabs);
    assert_eq!(app.session.execute("type.tabs.get", &json!({})).unwrap()["tabs"], tabs, "the paragraph follows its style");
}

#[test]
fn parses_command_params() {
    let f = command_fields("{name, type: custom|lastPageNumber|chapterNumber, text?, rule?: {on, weight}, flag?: bool} — creates");
    let keys: Vec<&str> = f.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["name", "type", "text", "rule", "flag"]);
    assert_eq!(f[1].choices, ["custom", "lastPageNumber", "chapterNumber"]);
    assert!(!f[0].optional && f[2].optional);
    assert!(f[4].boolean);
    assert!(command_fields("{}").is_empty());
    assert!(command_fields("no params").is_empty());
    // A parenthetical after the key describes the value.
    let f = command_fields("{angle (degrees, CCW), ids?}");
    let keys: Vec<&str> = f.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["angle", "ids"]);
    assert!(!f[0].optional && f[1].optional);
    assert_eq!(f[0].hint, "degrees, CCW");
    let f = command_fields("{scaleX? (%), ref?: 0..8, ids?: parent items (default: all)}");
    let keys: Vec<&str> = f.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["scaleX", "ref", "ids"]);
    assert!(f.iter().all(|f| f.optional));
    assert_eq!(f[0].hint, "%");
    assert_eq!(f[2].hint, "parent items (default: all)");
    // Every command with a "…" label parses without panicking.
    for c in designcraft_engine::command_specs() {
        let _ = command_fields(c.params);
    }
}

fn test_app() -> crate::DesignApp {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 1})).unwrap();
    app
}

#[test]
fn toc_dialog_keeps_the_character_styles_and_sorting_of_its_entries() {
    let mut app = test_app();
    app.session.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
    app.session.execute("style.character.create", &json!({"name": "Number"})).unwrap();
    app.session.execute("style.character.create", &json!({"name": "Dots"})).unwrap();
    let sid = app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Pears\nApples"})).unwrap()["story"]
        .clone();
    app.session.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 8})).unwrap();
    app.session.execute("style.paragraph.apply", &json!({"name": "Head"})).unwrap();
    app.session.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
    let entries = json!([{"style": "Head", "pageNumberStyle": "Number", "separatorStyle": "Dots", "sort": true}]);
    app.session.execute("toc.generate", &json!({"page": 2, "entries": entries})).unwrap();
    let before = app.session.active().unwrap().doc.toc.clone().unwrap();
    // The dialog shows the options, and OK (Replace Existing) writes them back unchanged.
    open_toc(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    let row = &toc_rows(d)[0];
    assert_eq!((row.page_number_style.as_str(), row.separator_style.as_str(), row.sort), ("Number", "Dots", true));
    let chars: Vec<String> = serde_json::from_value(d.fields["charStyles"].clone()).unwrap();
    assert_eq!(chars, ["Number", "Dots"], "[None] is the menu's first choice, not a style");
    let p = toc_params(&app, d);
    assert_eq!(
        (&p["entries"][0]["pageNumberStyle"], &p["entries"][0]["separatorStyle"], &p["entries"][0]["sort"]),
        (&json!("Number"), &json!("Dots"), &json!(true))
    );
    confirm(&mut app).expect("OK regenerates the table of contents");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.toc.as_ref().unwrap().entries, before.entries);
    // [None] and unsorted are left out of the params.
    let mut d = Dialog::new(TOC, json!({"included": [{"style": "Head", "level": 1, "separator": "^t"}]}));
    d.fields.insert("replace".into(), json!(true));
    let p = toc_params(&app, &d);
    assert!(p["entries"][0].get("pageNumberStyle").is_none() && p["entries"][0].get("sort").is_none(), "{p}");
}

#[test]
fn paragraph_style_options_dialog_saves_edits() {
    let mut app = test_app();
    let name = app.session.execute("style.paragraph.create", &json!({"name": "Body Copy"})).unwrap()["name"].as_str().unwrap().to_string();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": name, "p.align": "center"})));
    confirm(&mut app).expect("OK saves the style edit");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.styles.para(&name).unwrap().para.align, Some(designcraft_doc::Align::Center));
}

#[test]
fn paragraph_style_options_align_to_grid_shows_and_sets_the_style_grid_alignment() {
    use designcraft_doc::GridAlign;
    use egui_kittest::kittest::Queryable;
    let mut app = test_app();
    app.session.execute("style.paragraph.create", &json!({"name": "Grid Body", "para": {"gridAlign": "firstLineOnly"}})).unwrap();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Grid Body", "section": "indents"})));
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    let grid = |h: &egui_kittest::Harness<'static, crate::test_window::Window>| {
        h.state().app.session.active().unwrap().doc.styles.para("Grid Body").unwrap().para.grid_align
    };
    h.run_steps(4);
    h.get_by_value("First Line Only");
    confirm(&mut h.state_mut().app).unwrap();
    assert_eq!(grid(&h), Some(GridAlign::FirstLineOnly), "OK without edits keeps the style's alignment");
    h.state_mut().app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Grid Body", "section": "indents"})));
    h.run_steps(4);
    h.get_by_value("First Line Only").click();
    h.run_steps(3);
    h.get_by_label("All Lines").click();
    h.run_steps(3);
    confirm(&mut h.state_mut().app).unwrap();
    assert_eq!(grid(&h), Some(GridAlign::AllLines));
}

#[test]
fn delete_paragraph_style_dialog_removes_the_style_and_reassigns_text() {
    let mut app = test_app();
    let name = app.session.execute("style.paragraph.create", &json!({"name": "Caption"})).unwrap()["name"].as_str().unwrap().to_string();
    let sid = app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    app.session.execute("text.insert", &json!({"text": "Hello"})).unwrap();
    app.session.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    app.session.execute("style.paragraph.apply", &json!({"name": name})).unwrap();
    app.ui.dialog = Some(Dialog::new("deleteParagraphStyle", json!({"name": name, "replaceWith": designcraft_doc::BASIC_PARAGRAPH})));
    confirm(&mut app).expect("OK deletes the style");
    let st = app.session.active().unwrap();
    assert!(st.doc.styles.para(&name).is_none(), "style removed");
    let story = st.doc.stories.get(&designcraft_doc::StoryId(sid)).unwrap();
    assert_eq!(story.paras[0].style, designcraft_doc::BASIC_PARAGRAPH, "text reassigned to the replacement style");
}

#[test]
fn delete_paragraph_style_dialog_defaults_replacement_to_basic_paragraph() {
    let mut app = test_app();
    let name = app.session.execute("style.paragraph.create", &json!({"name": "Caption"})).unwrap()["name"].as_str().unwrap().to_string();
    // No `replaceWith` set — the dialog's default field.
    app.ui.dialog = Some(Dialog::new("deleteParagraphStyle", json!({"name": name})));
    confirm(&mut app).expect("OK deletes the style with the default replacement");
    let st = app.session.active().unwrap();
    assert!(st.doc.styles.para(&name).is_none());
}

#[test]
fn character_style_options_dialog_saves_edits() {
    let mut app = test_app();
    let name = app.session.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    app.ui.dialog = Some(Dialog::new("characterStyleOptions", json!({"name": name, "c.tracking": 20.0})));
    confirm(&mut app).expect("OK saves the style edit");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.styles.char_style(&name).unwrap().chars.tracking, Some(20.0));
}

#[test]
fn delete_character_style_dialog_removes_the_style_and_reassigns_text() {
    let mut app = test_app();
    let name = app.session.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    let sid = app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    app.session.execute("text.insert", &json!({"text": "Hello"})).unwrap();
    app.session.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 5})).unwrap();
    app.session.execute("style.character.apply", &json!({"name": name})).unwrap();
    app.ui.dialog = Some(Dialog::new("deleteCharacterStyle", json!({"name": name, "replaceWith": designcraft_doc::NO_CHAR_STYLE})));
    confirm(&mut app).expect("OK deletes the style");
    let st = app.session.active().unwrap();
    assert!(st.doc.styles.char_style(&name).is_none(), "style removed");
    let story = st.doc.stories.get(&designcraft_doc::StoryId(sid)).unwrap();
    assert_eq!(story.chars[0].format.style, designcraft_doc::NO_CHAR_STYLE, "text reassigned to the replacement style");
}

#[test]
fn delete_character_style_dialog_defaults_replacement_to_none() {
    let mut app = test_app();
    let name = app.session.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    // No `replaceWith` set — the dialog's default field.
    app.ui.dialog = Some(Dialog::new("deleteCharacterStyle", json!({"name": name})));
    confirm(&mut app).expect("OK deletes the style with the default replacement");
    let st = app.session.active().unwrap();
    assert!(st.doc.styles.char_style(&name).is_none());
}

/// File › Export EPUB… opens EPUB Export Options from the document's setting; OK stores a
/// changed Split Document as one undo step, and an unchanged one adds none.
#[test]
fn epub_export_passes_its_options_to_the_engine() {
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    let mut app = test_app();
    app.session.execute("style.paragraph.create", &json!({"name": "Chapter"})).unwrap();
    let r = app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "One\nTwo"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    for anchor in [0, 4] {
        app.session.execute("text.select", &json!({"story": sid, "anchor": anchor, "focus": anchor})).unwrap();
        app.session.execute("style.paragraph.apply", &json!({"name": "Chapter"})).unwrap();
    }
    let written: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = written.clone();
    app.services.write = Some(Box::new(move |_: &str, bytes: &[u8]| {
        *sink.lock().unwrap() = bytes.to_vec();
        Ok(())
    }));
    crate::menus::export_epub(&mut app, &json!({"path": "book.epub", "split": {"style": "Chapter"}})).unwrap();
    let bytes = written.lock().unwrap().clone();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    assert!(opf.contains("properties=\"cover-image\""), "the first page is the cover: {opf}");
    assert!(z.by_name("OEBPS/content2.xhtml").is_ok(), "the split override reaches the export");
    assert_eq!(app.session.active().unwrap().doc.settings.epub_split, designcraft_doc::EpubSplit::Off, "an override is not stored");
    crate::menus::export_epub(&mut app, &json!({"path": "book.epub", "cover": false})).unwrap();
    let bytes = written.lock().unwrap().clone();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    assert!(!opf.contains("cover-image"), "a caller's cover: false stays: {opf}");
}

#[test]
fn epub_export_options_store_split_document() {
    use designcraft_doc::EpubSplit;
    let mut app = test_app();
    app.session.execute("style.paragraph.create", &json!({"name": "Chapter"})).unwrap();
    let undo_steps = |app: &crate::DesignApp| app.session.active().map(|st| st.history.undo.len());
    app.run("app.exportEpub", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!((d.id.as_str(), d.b("split"), d.s("style").as_str()), ("epubExport", false, designcraft_doc::BASIC_PARAGRAPH));
    d.fields.insert("split".into(), json!(true));
    d.fields.insert("style".into(), json!("Chapter"));
    let before = undo_steps(&app);
    confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().doc.settings.epub_split, EpubSplit::Style("Chapter".into()));
    assert_eq!(undo_steps(&app), before.map(|n| n + 1));
    open_epub_export(&mut app);
    assert_eq!(app.ui.dialog.as_ref().map(|d| (d.b("split"), d.s("mode"), d.s("style"))), Some((true, "style".into(), "Chapter".into())));
    confirm(&mut app).unwrap();
    assert_eq!(undo_steps(&app), before.map(|n| n + 1), "unchanged: no undo step");
    open_epub_export(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("mode".into(), json!("exportTags"));
    confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().doc.settings.epub_split, EpubSplit::ExportTags);
    open_epub_export(&mut app);
    cancel(&mut app);
    assert_eq!(app.session.active().unwrap().doc.settings.epub_split, EpubSplit::ExportTags, "Cancel stores nothing");
}

/// EPUB Export Options › Cover Image: a PNG or JPEG file named there (typed, or picked with
/// Choose…) is the cover; left empty, the first page is, as before (#1934).
#[test]
fn epub_export_options_take_a_cover_image_file() {
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    let mut app = test_app();
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("cover.png");
    let bytes = b"\x89PNG\r\n\x1a\ncover".to_vec();
    std::fs::write(&png, &bytes).unwrap();
    let written: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = written.clone();
    app.services.write = Some(Box::new(move |_: &str, b: &[u8]| {
        *sink.lock().unwrap() = b.to_vec();
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(dir.path().join("book.epub").to_string_lossy().into_owned())));
    app.run("app.exportEpub", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("coverImage"), "", "no file by default: the first page is the cover");
    // Choose… puts the picked file into the field; OK passes it to the export.
    let path = png.to_string_lossy().into_owned();
    set_epub_cover(&mut app, path.clone()).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("coverImage"), path);
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    let out = written.lock().unwrap().clone();
    assert!(!out.is_empty(), "the EPUB was written");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
    let mut cover = Vec::new();
    z.by_name("OEBPS/images/cover.png").unwrap().read_to_end(&mut cover).unwrap();
    assert_eq!(cover, bytes, "the file is the cover image");
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    assert!(opf.contains("properties=\"cover-image\""), "{opf}");
    // The field is per export: the next dialog starts empty again.
    app.run("app.exportEpub", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("coverImage"), "");
    cancel(&mut app);
}

#[test]
fn pdf_export_defaults() {
    let d = Dialog::new("pdfExport", json!({}));
    let keys: Vec<&str> = d.fields.iter().map(|(k, _)| k.as_str()).collect();
    // serde_json::Map keeps keys sorted.
    let expected = [
        "bleed",
        "compressImages",
        "flatten",
        "marksBleed",
        "marksCrop",
        "marksOffset",
        "marksPageInfo",
        "marksWeight",
        "preset",
        "spreads",
        "standard",
        "tagged",
    ];
    assert_eq!(keys, expected);
    assert_eq!(d.fields["preset"].as_str(), Some("Desktop Printing"));
    assert_eq!(d.fields["standard"].as_str(), Some("none"));
    assert_eq!(d.fields["compressImages"].as_bool(), Some(false));
    assert_eq!(d.fields["flatten"].as_str(), Some(""));
    assert_eq!(d.fields["spreads"].as_bool(), Some(false));
    assert_eq!(d.fields["bleed"].as_bool(), Some(true));
    assert_eq!(d.fields["marksCrop"].as_bool(), Some(false));
    assert_eq!(d.fields["marksBleed"].as_bool(), Some(false));
    assert_eq!(d.fields["marksPageInfo"].as_bool(), Some(false));
    assert_eq!(d.fields["marksWeight"].as_str(), Some("0.25"));
    assert_eq!(d.fields["marksOffset"].as_str(), Some("6"));
    assert_eq!(d.fields["tagged"].as_bool(), Some(true));
}

#[test]
fn pdf_export_override_keeps_override() {
    let d = Dialog::new("pdfExport", json!({"bleed": false}));
    assert_eq!(d.fields["bleed"].as_bool(), Some(false));
    assert_eq!(d.fields["preset"].as_str(), Some("Desktop Printing"));
    assert_eq!(d.fields["tagged"].as_bool(), Some(true));
}

#[test]
fn pdf_export_preset_desktop_printing_clears_flatten() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.fields.insert("flatten".into(), json!("medium"));
    apply_pdf_preset(&mut d, "Desktop Printing");
    assert_eq!(d.s("standard"), "none");
    assert!(!d.b("compressImages"));
    assert!(!d.b("marksCrop"));
    assert!(!d.b("marksBleed"));
    assert!(!d.b("marksPageInfo"));
    assert_eq!(d.s("flatten"), "", "non-X-1a presets keep transparency live");
}

#[test]
fn pdf_export_preset_commercial_printing_clears_flatten() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.fields.insert("flatten".into(), json!("high"));
    apply_pdf_preset(&mut d, "Commercial Printing");
    assert_eq!(d.s("standard"), "none");
    assert!(d.b("compressImages"));
    assert!(d.b("marksCrop"));
    assert!(d.b("marksBleed"));
    assert!(!d.b("marksPageInfo"));
    assert_eq!(d.s("flatten"), "");
}

#[test]
fn pdf_export_preset_screen_and_email_keeps_transparency_live() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.fields.insert("flatten".into(), json!("low"));
    apply_pdf_preset(&mut d, "Screen and Email");
    assert_eq!(d.s("standard"), "none");
    assert!(d.b("compressImages"));
    assert!(!d.b("marksCrop"));
    assert!(!d.b("marksBleed"));
    assert!(!d.b("marksPageInfo"));
    assert_eq!(d.s("flatten"), "");
}

/// The PDF/X-1a preset exports X-1a with the High Resolution flattener and printer's marks.
#[test]
fn pdf_export_preset_pdf_x1a_flattens_at_high_resolution() {
    let mut d = Dialog::new("pdfExport", json!({}));
    apply_pdf_preset(&mut d, "PDF/X-1a:2003");
    assert_eq!(d.s("standard"), "x1a");
    assert_eq!(d.s("flatten"), "high");
    assert!(d.b("marksCrop") && d.b("marksBleed"));
    assert!(PDF_EXPORT_PRESETS.contains(&"PDF/X-1a:2003"));
}

#[test]
fn pdf_export_preset_pdf_x4_clears_flatten() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.fields.insert("flatten".into(), json!("medium"));
    apply_pdf_preset(&mut d, "PDF/X-4");
    assert_eq!(d.s("standard"), "x4");
    assert!(!d.b("compressImages"));
    assert!(d.b("marksCrop"));
    assert!(d.b("marksBleed"));
    assert!(!d.b("marksPageInfo"));
    assert_eq!(d.s("flatten"), "");
}

#[test]
fn pdf_export_preset_pdf_a2b_clears_flatten() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.fields.insert("flatten".into(), json!("low"));
    apply_pdf_preset(&mut d, "PDF/A-2b");
    assert_eq!(d.s("standard"), "a2b");
    assert!(!d.b("compressImages"));
    assert!(!d.b("marksCrop"));
    assert!(!d.b("marksBleed"));
    assert!(!d.b("marksPageInfo"));
    assert_eq!(d.s("flatten"), "");
}

#[test]
fn open_pdf_export_seeds_fields_from_settings() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.pdf_export.standard = "x4".into();
    app.ui.pdf_export.tagged = false;
    app.ui.pdf_export.marks_crop = true;
    app.ui.pdf_export.flatten = String::new();
    app.ui.flattener = "medium".into();
    open_pdf_export(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.id, "pdfExport");
    assert_eq!(d.s("standard"), "x4");
    assert!(!d.b("tagged"));
    assert!(d.b("marksCrop"));
    assert_eq!(d.s("pages"), "all");
    assert_eq!(d.s("flatten"), "medium", "empty flatten falls back to the global flattener");
    assert_eq!(d.s("title"), "", "no document → empty title");

    // A non-empty persisted flatten is used verbatim, not the global fallback.
    app.ui.pdf_export.flatten = "low".into();
    app.ui.flattener = "medium".into();
    open_pdf_export(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("flatten"), "low");

    // An explicit No Flattening choice (flatten = "", flatten_chosen = true) keeps "" without falling back to the global flattener.
    app.ui.pdf_export.flatten = String::new();
    app.ui.pdf_export.flatten_chosen = true;
    app.ui.flattener = "medium".into();
    open_pdf_export(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("flatten"), "");

    // Choosing a flattener via Edit › Transparency Flattener Presets updates app.ui.flattener,
    // switches pdf_export to follow it (marking preset Custom), and updates the menu checkmark.
    app.run("app.flattener", json!({"preset": "high"})).unwrap();
    assert_eq!(app.ui.flattener, "high");
    assert!(app.ui.pdf_export.uses_global_flatten());
    assert_eq!(app.ui.pdf_export.resolved_flatten(&app.ui.flattener), "high");
    assert_eq!(app.ui.pdf_export.preset, "Custom");
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": ""})), Some(false));
    open_pdf_export(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("flatten"), "high");
}

#[test]
fn pdf_export_preset_custom_changes_nothing() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.fields.insert("standard".into(), json!("x4"));
    d.fields.insert("compressImages".into(), json!(true));
    d.fields.insert("marksCrop".into(), json!(true));
    d.fields.insert("marksBleed".into(), json!(true));
    d.fields.insert("marksPageInfo".into(), json!(true));
    d.fields.insert("flatten".into(), json!("high"));
    let before = d.fields.clone();
    apply_pdf_preset(&mut d, "Custom");
    assert_eq!(d.fields, before);
}

#[test]
fn confirm_pdf_export_writes_file_and_persists_settings() {
    use std::sync::{Arc, Mutex};
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let writes: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |path: &str, bytes: &[u8]| {
        sink.lock().unwrap().push((path.to_string(), bytes.to_vec()));
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/designcraft-test.pdf".into())));

    app.ui.dialog = Some(Dialog::new("pdfExport", json!({})));
    {
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("standard".into(), json!("x4"));
        d.fields.insert("bleed".into(), json!(false));
        d.fields.insert("marksCrop".into(), json!(true));
        d.fields.insert("tagged".into(), json!(false));
        d.fields.insert("title".into(), json!("Report"));
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();

    let got = writes.lock().unwrap();
    assert_eq!(got.len(), 1, "confirming the dialog writes exactly one file");
    assert_eq!(got[0].0, "/tmp/designcraft-test.pdf");
    assert!(got[0].1.starts_with(b"%PDF"), "the written bytes are a PDF");
    drop(got);

    assert_eq!(app.ui.pdf_export.standard, "x4");
    assert!(!app.ui.pdf_export.bleed);
    assert!(app.ui.pdf_export.marks_crop);
    assert!(!app.ui.pdf_export.tagged);
}

fn make_checker_png_b64(side: u32) -> String {
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let v = if ((x + y) / 4).is_multiple_of(2) { 20u8 } else { 235u8 };
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let png = designcraft_render::Rendered { width: side, height: side, pixels }.to_png();
    designcraft_engine::cmd::base64_encode(&png)
}

fn select_pdf_preset(d: &mut Dialog, preset: &str) {
    d.fields.insert("preset".into(), json!(preset));
    apply_pdf_preset(d, preset);
}

#[test]
fn pdf_export_presets_keep_full_png_resolution_with_effects_and_blending() {
    use std::sync::{Arc, Mutex};
    let b64_blend = make_checker_png_b64(400);
    let b64_feather = make_checker_png_b64(440);

    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let blended = app.run("file.place", json!({"base64": &b64_blend, "name": "blend.png", "x": 36, "y": 36, "width": 200})).unwrap()["id"].clone();
    app.run("object.effects", json!({"ids": [blended], "blend": "Multiply"})).unwrap();
    let feathered =
        app.run("file.place", json!({"base64": &b64_feather, "name": "grad.png", "x": 260, "y": 36, "width": 200})).unwrap()["id"].clone();
    app.run("object.gradientFeather", json!({"ids": [feathered], "from": [260, 136], "to": [460, 136]})).unwrap();

    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |_path: &str, bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/preset-resolution-test.pdf".into())));

    // 1. "Screen and Email" must keep transparency live instead of flattening effects/blends to 72 ppi.
    open_pdf_export(&mut app);
    {
        let d = app.ui.dialog.as_mut().unwrap();
        select_pdf_preset(d, "Screen and Email");
        assert_eq!(d.s("flatten"), "");
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.pdf_export.preset, "Screen and Email");
    assert_eq!(app.ui.pdf_export.flatten, "");
    assert!(app.ui.pdf_export.flatten_chosen);
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": ""})), Some(true));

    // 2. Switching away from a prior "low" choice (via Edit › Transparency Flattener Presets) must not re-flatten at 72 ppi.
    app.run("app.flattener", json!({"preset": "low"})).unwrap();
    assert_eq!(app.ui.pdf_export.preset, "Custom");
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(true));
    open_pdf_export(&mut app);
    {
        let d = app.ui.dialog.as_mut().unwrap();
        assert_eq!(d.s("flatten"), "low");
        select_pdf_preset(d, "Desktop Printing");
        assert_eq!(d.s("flatten"), "");
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.pdf_export.preset, "Desktop Printing");
    assert_eq!(app.ui.pdf_export.flatten, "");
    assert!(app.ui.pdf_export.flatten_chosen);
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": ""})), Some(true));
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(false));

    // 3. Reopening the dialog without re-selecting the preset must keep flatten = "" (not fall back to "low").
    open_pdf_export(&mut app);
    {
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.s("flatten"), "");
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.pdf_export.preset, "Desktop Printing");
    assert_eq!(app.ui.pdf_export.flatten, "");
    assert!(app.ui.pdf_export.flatten_chosen);

    let pdfs = writes.lock().unwrap();
    assert_eq!(pdfs.len(), 3);
    for (i, pdf) in pdfs.iter().enumerate() {
        let text = String::from_utf8_lossy(pdf);
        assert!(text.contains("/Width 400"), "export #{i} should keep 400px blended PNG unflattened");
        assert!(text.contains("/Width 440"), "export #{i} should keep 440px feathered PNG unflattened");
    }
}

#[test]
fn pdf_export_interactive_keeps_transparency_after_print_export() {
    use std::sync::{Arc, Mutex};
    let b64_blend = make_checker_png_b64(400);

    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let blended = app.run("file.place", json!({"base64": &b64_blend, "name": "blend.png", "x": 36, "y": 36, "width": 200})).unwrap()["id"].clone();
    app.run("object.effects", json!({"ids": [blended], "blend": "Multiply"})).unwrap();

    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |_path: &str, bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/interactive-transparency-test.pdf".into())));

    // 1. Confirm Print PDF with PDF/X-1a:2003 -> flattens print export without mutating app.ui.flattener.
    open_pdf_export(&mut app);
    {
        let d = app.ui.dialog.as_mut().unwrap();
        select_pdf_preset(d, "PDF/X-1a:2003");
        assert_eq!(d.s("flatten"), "high");
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.pdf_export.preset, "PDF/X-1a:2003");
    assert_eq!(app.ui.flattener, "");
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));

    // 2. Interactive PDF export must keep live transparency instead of inheriting "high".
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    app.settle_dialogs();
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));

    // 3. Confirm Print PDF with Custom + Low (non-X-1a) -> flattens print export without mutating app.ui.flattener.
    open_pdf_export(&mut app);
    {
        let d = app.ui.dialog.as_mut().unwrap();
        select_pdf_preset(d, "Custom");
        d.fields.insert("standard".into(), json!("none"));
        d.fields.insert("flatten".into(), json!("low"));
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.flattener, "");
    assert_eq!(app.ui.pdf_export.standard, "none");
    assert_eq!(app.ui.pdf_export.preset, "Custom");
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(true));

    // 4. Subsequent Interactive PDF export must still keep live transparency instead of inheriting "low".
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    app.settle_dialogs();

    // 5. Explicit global flattener via Edit › Transparency Flattener Presets must also not flatten Interactive PDF.
    app.run("app.flattener", json!({"preset": "low"})).unwrap();
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.flattener, "low", "interactive export should not clobber the global flattener");

    // 6. Explicit flattener override passed directly by a caller still works.
    app.run("app.exportInteractivePdf", json!({"path": "/tmp/interactive-explicit-low.pdf", "flatten": "low"})).unwrap();

    let pdfs = writes.lock().unwrap();
    assert_eq!(pdfs.len(), 6);
    let as_text: Vec<_> = pdfs.iter().map(|b| String::from_utf8_lossy(b)).collect();
    assert!(!as_text[0].contains("/Width 400"), "PDF/X-1a print export should flatten blended image");
    assert!(as_text[1].contains("/Width 400"), "Interactive PDF after PDF/X-1a must keep 400px blended PNG unflattened");
    assert!(!as_text[2].contains("/Width 400"), "Custom+Low print export should flatten blended image");
    assert!(as_text[3].contains("/Width 400"), "Interactive PDF after Custom+Low must keep 400px blended PNG unflattened");
    assert!(as_text[4].contains("/Width 400"), "Interactive PDF after app.flattener low must keep 400px blended PNG unflattened");
    assert!(!as_text[5].contains("/Width 400"), "Explicit flatten override on Interactive PDF should still flatten");
}

#[test]
fn pdf_export_scripted_does_not_inherit_dialog_flattener() {
    use std::sync::{Arc, Mutex};
    let b64_blend = make_checker_png_b64(400);

    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let blended = app.run("file.place", json!({"base64": &b64_blend, "name": "blend.png", "x": 36, "y": 36, "width": 200})).unwrap()["id"].clone();
    app.run("object.effects", json!({"ids": [blended], "blend": "Multiply"})).unwrap();

    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |_path: &str, bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/scripted-transparency-test.pdf".into())));

    // 1. Scripted app.exportPdf keeps live transparency by default.
    app.run("app.exportPdf", json!({"path": "/tmp/a.pdf"})).unwrap();

    // 2. Confirming File › Export PDF with PDF/X-1a:2003 flattens that export, not subsequent scripted exports.
    open_pdf_export(&mut app);
    select_pdf_preset(app.ui.dialog.as_mut().unwrap(), "PDF/X-1a:2003");
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.flattener, "");
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));

    app.run("app.exportPdf", json!({"path": "/tmp/b.pdf"})).unwrap();

    // 3. Confirming File › Export PDF with Custom + Low flattens that export, not subsequent scripted exports.
    open_pdf_export(&mut app);
    {
        let d = app.ui.dialog.as_mut().unwrap();
        select_pdf_preset(d, "Custom");
        d.fields.insert("standard".into(), json!("none"));
        d.fields.insert("flatten".into(), json!("low"));
    }
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(app.ui.flattener, "");
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "low"})), Some(true));

    app.run("app.exportPdf", json!({"path": "/tmp/c.pdf"})).unwrap();

    // 4. Choosing Edit › Transparency Flattener Presets explicitly applies to scripted app.exportPdf.
    app.run("app.flattener", json!({"preset": "low"})).unwrap();
    app.run("app.exportPdf", json!({"path": "/tmp/d.pdf"})).unwrap();

    // 5. Confirming Desktop Printing in the dialog clears flattening for menu, dialog, and scripted export.
    open_pdf_export(&mut app);
    select_pdf_preset(app.ui.dialog.as_mut().unwrap(), "Desktop Printing");
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": ""})), Some(true));
    app.run("app.exportPdf", json!({"path": "/tmp/e.pdf"})).unwrap();

    // 6. Explicit flatten parameter on scripted app.exportPdf still flattens.
    app.run("app.exportPdf", json!({"path": "/tmp/f.pdf", "flatten": "low"})).unwrap();

    // 7. PDF/X-1a:2003 + explicit app.flattener "high" keeps flattening scripted exports across a
    //    preferences save/reload, whereas dialog-only PDF/X-1a:2003 keeps scripted exports live.
    open_pdf_export(&mut app);
    select_pdf_preset(app.ui.dialog.as_mut().unwrap(), "PDF/X-1a:2003");
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    let dialog_only_bytes = serde_json::to_vec(&app.ui).unwrap();

    app.run("app.flattener", json!({"preset": "high"})).unwrap();
    assert_eq!(app.ui.pdf_export.preset, "PDF/X-1a:2003");
    assert!(app.ui.pdf_export.uses_global_flatten());
    let global_high_bytes = serde_json::to_vec(&app.ui).unwrap();

    app.ui = crate::UiState::read_preferences(&global_high_bytes).unwrap().ui;
    assert_eq!(app.ui.pdf_export.preset, "PDF/X-1a:2003");
    assert!(app.ui.pdf_export.uses_global_flatten());
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));
    app.run("app.exportPdf", json!({"path": "/tmp/g.pdf"})).unwrap();

    app.ui = crate::UiState::read_preferences(&dialog_only_bytes).unwrap().ui;
    assert_eq!(app.ui.pdf_export.preset, "PDF/X-1a:2003");
    assert!(!app.ui.pdf_export.uses_global_flatten());
    assert_eq!(crate::menus::checked(&app, "app.flattener", &json!({"preset": "high"})), Some(true));
    app.run("app.exportPdf", json!({"path": "/tmp/h.pdf"})).unwrap();

    let pdfs = writes.lock().unwrap();
    assert_eq!(pdfs.len(), 12);
    let as_text: Vec<_> = pdfs.iter().map(|b| String::from_utf8_lossy(b)).collect();
    assert!(as_text[0].contains("/Width 400"), "initial scripted export keeps 400px PNG unflattened");
    assert!(!as_text[1].contains("/Width 400"), "PDF/X-1a dialog export flattens");
    assert!(as_text[2].contains("/Width 400"), "scripted export after PDF/X-1a keeps 400px PNG unflattened");
    assert!(!as_text[3].contains("/Width 400"), "Custom+Low dialog export flattens");
    assert!(as_text[4].contains("/Width 400"), "scripted export after Custom+Low keeps 400px PNG unflattened");
    assert!(!as_text[5].contains("/Width 400"), "scripted export after explicit app.flattener low flattens");
    assert!(as_text[6].contains("/Width 400"), "Desktop Printing dialog export keeps 400px PNG unflattened");
    assert!(as_text[7].contains("/Width 400"), "scripted export after Desktop Printing keeps 400px PNG unflattened");
    assert!(!as_text[8].contains("/Width 400"), "scripted export with explicit flatten=low flattens");
    assert!(!as_text[9].contains("/Width 400"), "PDF/X-1a dialog export before reload flattens");
    assert!(!as_text[10].contains("/Width 400"), "reloaded PDF/X-1a + explicit global high keeps flattening scripted export");
    assert!(as_text[11].contains("/Width 400"), "reloaded dialog-only PDF/X-1a keeps scripted export unflattened");
}

#[test]
fn update_link_asks_before_replacing_edits_made_in_the_layout() {
    let dir = std::env::temp_dir().join(format!("dc-update-link-dialog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.txt");
    std::fs::write(&path, "One").unwrap();
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let r = app.session.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "rect": [72, 72, 300, 200]})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let text = |app: &crate::DesignApp| app.session.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();

    // Not edited in the layout: updates without asking.
    std::fs::write(&path, "Two").unwrap();
    crate::panels::properties::update_links(&mut app, json!({"story": sid}));
    assert!(app.ui.dialog.is_none());
    assert_eq!(text(&app), "Two");

    // Edited in the layout: asks first; Cancel changes nothing.
    app.session.execute("story.setText", &json!({"story": sid, "text": "Mine"})).unwrap();
    std::fs::write(&path, "Three").unwrap();
    crate::panels::properties::update_links(&mut app, json!({"story": sid}));
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.id.as_str(), d.s("files").as_str()), ("updateLink", "note.txt"));
    app.ui.dialog = None;
    assert_eq!(text(&app), "Mine");

    // Window › Links › Update Link (all links) asks too; confirming updates.
    crate::menus::activate(&mut app, "links.update", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("updateLink"));
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
    assert_eq!(text(&app), "Three");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn confirm_pdf_export_cancelled_save_writes_nothing() {
    use std::sync::{Arc, Mutex};
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    let writes: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |path: &str, bytes: &[u8]| {
        sink.lock().unwrap().push((path.to_string(), bytes.to_vec()));
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));

    app.ui.dialog = Some(Dialog::new("pdfExport", json!({})));
    let r = confirm(&mut app).unwrap();
    assert_eq!(r, Value::Null);
    app.settle_dialogs();
    assert!(writes.lock().unwrap().is_empty(), "cancelling the save picker must not write");
}

use designcraft_doc::{CharAttrs, CharacterStyle};

/// A document with character styles Base (bold) and Emphasis (italic) on the first two letters.
fn styled_app() -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.character.create", json!({"name": "Base", "chars": {"fontStyle": "Bold"}})).unwrap();
    app.run("style.character.create", json!({"name": "Emphasis", "chars": {"fontStyle": "Italic"}})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hi there"})).unwrap();
    app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 2})).unwrap();
    app.run("style.character.apply", json!({"name": "Emphasis"})).unwrap();
    app
}

/// One control-channel request, as the control port or MCP would send it.
fn ctl(app: &mut DesignApp, method: &str, params: Value) -> Value {
    let (req, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &egui::Context::default(), &req) {
        crate::control::Outcome::Done(v) => v,
        crate::control::Outcome::Screenshot { .. } => Value::Null,
    }
}

fn char_style(app: &DesignApp, name: &str) -> Option<CharacterStyle> {
    app.session.active().and_then(|st| st.doc.styles.char_style(name).cloned())
}

#[test]
fn character_style_options_set_exactly_the_edited_attributes() {
    let mut app = styled_app();
    assert_eq!(ctl(&mut app, "ui.dialog.open", json!({"id": "characterStyleOptions", "fields": {"name": "Emphasis"}}))["ok"], true);
    ctl(&mut app, "ui.dialog.set", json!({"field": "c.size", "value": 14}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "c.fill", "value": "[Paper]"}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "basedOn", "value": "Base"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert!(app.ui.dialog.is_none());
    let st = char_style(&app, "Emphasis").unwrap();
    assert_eq!(st.based_on.as_deref(), Some("Base"));
    assert_eq!(st.chars, CharAttrs { font_style: Some("Italic".into()), size: Some(14.0), fill: Some("[Paper]".into()), ..Default::default() });
}

#[test]
fn character_style_options_unset_cleared_fields_and_rename_every_use() {
    let mut app = styled_app();
    ctl(&mut app, "ui.dialog.open", json!({"id": "characterStyleOptions", "fields": {"name": "Emphasis"}}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "c.fontStyle", "value": null}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "rename", "value": "Strong"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert!(char_style(&app, "Emphasis").is_none());
    assert!(char_style(&app, "Strong").unwrap().chars.is_empty());
    let st = app.session.active().unwrap();
    let story = st.doc.stories.values().next().unwrap();
    assert!(story.chars.iter().any(|r| r.format.style == "Strong"));
    // A taken name keeps the dialog open with the reason.
    ctl(&mut app, "ui.dialog.open", json!({"id": "characterStyleOptions", "fields": {"name": "Strong"}}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "rename", "value": "Base"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], false);
    assert!(app.ui.dialog.as_ref().is_some_and(|d| !d.s("status").is_empty()));
    assert!(char_style(&app, "Strong").is_some());
}

#[test]
fn new_character_style_opens_its_options_and_creates_the_style() {
    let mut app = styled_app();
    crate::menus::activate(&mut app, "style.character.create", &Value::Null);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!((d.id.as_str(), d.b("new"), d.s("rename").as_str()), ("characterStyleOptions", true, "Character Style 1"));
    ctl(&mut app, "ui.dialog.set", json!({"field": "c.size", "value": 9}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    let st = char_style(&app, "Character Style 1").unwrap();
    // The selected text's own Italic (its Emphasis style) comes along, as InDesign's New
    // Character Style takes it.
    assert_eq!((st.based_on, st.chars), (None, CharAttrs { size: Some(9.0), font_style: Some("Italic".into()), ..Default::default() }));
    crate::menus::activate(&mut app, "style.character.create", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("rename"), "Character Style 2");
}

#[test]
fn new_paragraph_style_opens_its_options_and_creates_the_style() {
    let mut app = styled_app();
    crate::menus::activate(&mut app, "style.paragraph.create", &Value::Null);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!((d.id.as_str(), d.b("new"), d.s("rename").as_str()), ("paragraphStyleOptions", true, "Paragraph Style 1"));
    ctl(&mut app, "ui.dialog.set", json!({"field": "c.size", "value": 20}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "basedOn", "value": designcraft_doc::BASIC_PARAGRAPH}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    let st = app.session.active().unwrap().doc.styles.para("Paragraph Style 1").cloned().unwrap();
    assert_eq!(st.based_on.as_deref(), Some(designcraft_doc::BASIC_PARAGRAPH));
    // The selected text's own Italic comes along, as InDesign's New Paragraph Style takes it.
    assert_eq!(st.chars, CharAttrs { size: Some(20.0), font_style: Some("Italic".into()), ..Default::default() });
}

#[test]
fn style_rows_open_their_options_except_none() {
    let mut app = styled_app();
    open_style_options(&mut app, false, "Emphasis");
    let d = app.ui.dialog.take().unwrap();
    assert_eq!((d.id.as_str(), d.s("name").as_str()), ("characterStyleOptions", "Emphasis"));
    open_style_options(&mut app, false, designcraft_doc::NO_CHAR_STYLE);
    assert!(app.ui.dialog.is_none());
    open_style_options(&mut app, true, designcraft_doc::BASIC_PARAGRAPH);
    assert_eq!(app.ui.dialog.take().unwrap().id, "paragraphStyleOptions");
}

#[test]
fn style_options_sections_draw() {
    let mut app = styled_app();
    let ctx = egui::Context::default();
    let frame = |app: &mut DesignApp| {
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                max_texture_side: Some(8192),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            });
            out.textures_delta.clear();
        }
    };
    for lang in ["", "ar"] {
        app.run("app.language", json!({"lang": lang})).unwrap();
        for fields in [json!({"name": "Emphasis"}), json!({"new": true}), json!({"name": "Emphasis", "c.size": null, "c.underline": false})] {
            for section in ["general", "chars", "advanced", "color", "openType", "underline", "strikethrough"] {
                let mut f = fields.clone();
                f["section"] = json!(section);
                app.ui.dialog = Some(Dialog::new("characterStyleOptions", f));
                frame(&mut app);
                assert!(app.ui.dialog.is_some(), "{section} stays open");
            }
        }
        for section in
            ["general", "chars", "advanced", "border", "shading", "keep", "span", "bullets", "color", "openType", "underline", "strikethrough"]
        {
            for fields in [
                json!({"new": true}),
                json!({"new": true, "p.listType": "bullets", "p.spanColumns": {"kind": "span", "columns": 0}, "p.borderOn": true}),
                json!({"new": true, "p.listType": "numbers", "p.startAt": 1, "p.spanColumns": {"kind": "split", "columns": 2}, "p.keepLinesTogether": true}),
            ] {
                let mut f = fields;
                f["section"] = json!(section);
                app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", f));
                frame(&mut app);
                assert!(app.ui.dialog.is_some(), "{section} stays open");
            }
        }
    }
}

#[test]
fn dragging_the_title_moves_the_dialog_and_dragging_the_body_does_not() {
    use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    fn drag(h: &mut Harness<'static, DesignApp>, from: Pos2, to: Pos2) {
        h.event(Event::PointerMoved(from));
        h.run_steps(1);
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        for step in 1..=8 {
            h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 8.0)));
            h.run_steps(1);
        }
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(3);
    }
    let rect = |h: &Harness<'static, DesignApp>| h.ctx.memory(|m| m.area_rect(egui::Id::unique("dialog"))).unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.ui.dialog = Some(Dialog::new("insertTable", Value::Null));
    let mut ready = false;
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(crate::theme::Brightness::default()));
                ready = true;
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    let centred = rect(&h);
    assert!((centred.center() - egui::pos2(600.0, 400.0)).length() < 1.0, "{centred:?}");
    assert!(centred.width() < 1000.0 && centred.height() < 700.0, "the area is the dialog, not the backdrop: {centred:?}");

    let title = h.get_by_label("Insert Table").rect().center();
    drag(&mut h, title, title + vec2(100.0, 60.0));
    let moved = rect(&h);
    assert!((moved.min - centred.min - vec2(100.0, 60.0)).length() < 2.0, "{centred:?} -> {moved:?}");

    let body = egui::pos2(moved.right() - 40.0, moved.center().y);
    drag(&mut h, body, body + vec2(-150.0, 80.0));
    assert_eq!(rect(&h), moved, "a drag in the body leaves the dialog in place");

    // The title row stays inside the top edge.
    let title = h.get_by_label("Insert Table").rect().center();
    drag(&mut h, title, title - vec2(0.0, 1000.0));
    assert!(rect(&h).top().abs() < 1.0, "{:?}", rect(&h));

    // Opened again, the dialog starts centred.
    h.state_mut().ui.dialog = None;
    h.run_steps(2);
    h.state_mut().ui.dialog = Some(Dialog::new("insertTable", Value::Null));
    h.run_steps(4);
    assert!((rect(&h).center() - centred.center()).length() < 1.0, "{:?}", rect(&h));

    // Past the left edge, about 100 px of the title row stays inside.
    let title = h.get_by_label("Insert Table").rect().center();
    drag(&mut h, title, title - vec2(900.0, 0.0));
    assert!((rect(&h).right() - 100.0).abs() < 2.0, "{:?}", rect(&h));
}

#[test]
fn the_new_document_window_drags_mostly_aside_and_keeps_its_preview() {
    use egui::{Event, Modifiers, PointerButton, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    let rect = |h: &Harness<'static, DesignApp>| h.ctx.memory(|m| m.area_rect(egui::Id::unique("dialog"))).unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "A"})).unwrap();
    app.ui.new_document_preview = true;
    app.run("app.newDocumentDialog", json!({})).unwrap();
    let mut ready = false;
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(crate::theme::Brightness::default()));
                ready = true;
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(6);
    let preview = h.state().session.new_document_preview();
    assert!(preview.is_some(), "Preview is on");
    let centred = rect(&h);
    assert!(centred.width() > 900.0, "{centred:?}");
    let from = h.get_all_by_label("New Document").map(|n| n.rect().center()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    let to = from + vec2(1300.0, 0.0);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 8.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    // All but 100 px of the window's width is past the right edge, over the preview.
    assert!((rect(&h).left() - 1300.0).abs() < 2.0, "{:?}", rect(&h));
    let app = h.state();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("newDocument"));
    assert_eq!(app.session.new_document_preview(), preview, "moving the window keeps the preview");
    assert_eq!(app.session.documents().len(), 2);
}

#[test]
fn margins_dialog_reads_bare_numbers_in_the_ruler_unit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "millimeters"})).unwrap();
    crate::menus::activate(&mut app, "layout.marginsAndColumns", &Value::Null);
    for k in ["marginTop", "marginBottom", "marginInside", "marginOutside"] {
        ctl(&mut app, "ui.dialog.set", json!({"field": k, "value": "15"}));
    }
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    let top = app.session.active().unwrap().doc.page(0).unwrap().margins.top;
    assert!((top - 15.0 * 72.0 / 25.4).abs() < 0.01, "top margin was {top} pt");
}
fn facing_app(pages: u64) -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": pages, "facingPages": true})).unwrap();
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
    app
}

fn guide_counts(app: &DesignApp) -> Vec<usize> {
    let doc = &app.session.active().unwrap().doc;
    (0..doc.page_count()).map(|abs| doc.page(abs).unwrap().guides.len()).collect()
}

/// The eyedropper takes the colour the canvas shows: with Proof Colors the proofed colour, and
/// with the ink-limit preview the warning colour over the limit.
#[test]
fn the_eyedropper_samples_what_proof_colors_and_the_ink_limit_show() {
    use egui_kittest::Harness;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("swatch.create", json!({"name": "Vivid Green", "color": [0, 255, 0]})).unwrap();
    let id = app.run("frame.create", json!({"rect": [36, 36, 560, 700], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    app.run("object.fill", json!({"ids": [id], "swatch": "Vivid Green"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    let target = {
        let app = h.state();
        let doc = &app.session.doc().unwrap().doc;
        let layout = designcraft_tools::CanvasLayout::new(doc, false);
        let v = *app.view().unwrap();
        crate::canvas::Xf::new(app.canvas_rect.unwrap(), &v).to_screen(layout.slots[0].xf * designcraft_geom::Point::new(300.0, 600.0))
    };
    let ctx = h.ctx.clone();
    let sample = |h: &mut Harness<'_, DesignApp>| crate::canvas::color_at(h.state_mut(), &ctx, target).expect("on the page");
    // What a view makes of the plain colour, as the canvas texture gets it.
    let shown = |c: [u8; 3], view: &dyn Fn(&mut designcraft_render::Rendered)| {
        let mut img = designcraft_render::Rendered { width: 1, height: 1, pixels: vec![c[0], c[1], c[2], 255] };
        view(&mut img);
        [img.pixels[0], img.pixels[1], img.pixels[2]]
    };
    let plain = sample(&mut h);
    h.state_mut().ui.proof_colors = true;
    let setup = h.state().ui.proof_setup.clone();
    let proofed = sample(&mut h);
    assert_eq!(proofed, shown(plain, &|img| designcraft_render::proof_view(img, &setup)));
    assert_ne!(proofed, plain, "the proof changes this green");
}

/// The course's chapter 23: the Color Picker's eyedropper, dragged from the picker onto the
/// page and let go there, takes the colour the page shows.
#[test]
fn the_color_pickers_eyedropper_takes_a_colour_off_the_page() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [36, 36, 560, 700], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    app.run("swatch.create", json!({"name": "Eyedrop Red", "color": {"c": 0, "m": 100, "y": 100, "k": 0}})).unwrap();
    app.run("object.fill", json!({"ids": [id], "swatch": "Eyedrop Red"})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#000000"})));
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    // Where the frame shows on screen.
    let target = {
        let app = h.state();
        let doc = &app.session.doc().unwrap().doc;
        let layout = designcraft_tools::CanvasLayout::new(doc, false);
        let v = *app.view().unwrap();
        crate::canvas::Xf::new(app.canvas_rect.unwrap(), &v).to_screen(layout.slots[0].xf * designcraft_geom::Point::new(300.0, 600.0))
    };
    let from = h.get_by_label("Eyedropper: drag it onto the page").rect().center();
    h.hover_at(from);
    h.drag_at(from);
    h.run_steps(1);
    for k in 1..=4 {
        h.hover_at(from + (target - from) * (k as f32 / 4.0));
        h.run_steps(1);
    }
    h.drop_at(target);
    h.run_steps(3);
    let d = h.state().ui.dialog.as_ref().expect("the picker stays open");
    let [r, g, b, _] = h.state().session.doc().unwrap().doc.resolve_color("Eyedrop Red", 1.0).unwrap().to_rgba8(1.0);
    let got: Vec<f64> = d.fields["rgb"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    for (a, e) in got.iter().zip([r, g, b]) {
        assert!((a - f64::from(e)).abs() <= 3.0, "{got:?} vs {:?}", [r, g, b]);
    }
    assert!(d.b("edited"));
    // Let go off the page (here, on the dialog's own field area): no colour, nothing changes.
    let hex = d.s("hex");
    h.hover_at(from);
    h.drag_at(from);
    h.run_steps(1);
    h.hover_at(from + egui::vec2(-40.0, 0.0));
    h.run_steps(1);
    h.drop_at(egui::pos2(2.0, 2.0));
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_ref().unwrap().s("hex"), hex);
    // Let go over the picker's own colour field, with the page under it: nothing either.
    let field = h.get_by_label("Color field").rect().center();
    let ctx = h.ctx.clone();
    assert!(crate::canvas::color_at(h.state_mut(), &ctx, field).is_some(), "the page lies under the field");
    h.hover_at(from);
    h.drag_at(from);
    h.run_steps(1);
    h.hover_at(field);
    h.run_steps(1);
    h.drop_at(field);
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_ref().unwrap().s("hex"), hex, "the picker isn't sampled");
}

/// The Color Picker laid out as InDesign's: a field and a slider for the component whose radio
/// is on, the new colour over the old one, and the values in every space.
#[test]

fn the_color_picker_keeps_a_typed_cmyk_value_the_colour_shown_does_not_change_with() {
    use egui_kittest::kittest::Queryable;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "cmyk": [0.0, 0.0, 0.0, 100.0], "text": false})));
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.run_steps(3);
    // A C typed at 100% K is kept, whether or not the colour shown changes with it.
    let rgb = h.state().app.ui.dialog.as_ref().unwrap().fields.get("rgb").cloned();
    h.get_by_label("C").focus();
    h.run_steps(1);
    h.event(egui::Event::Text("50".into()));
    h.run_steps(2);
    let d = h.state().app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.fields["cmyk"], json!([50.0, 0.0, 0.0, 100.0]), "rgb {:?} (was {rgb:?})", d.fields.get("rgb"));
    assert!(d.b("edited"));
}

#[test]
fn the_color_picker_picks_on_its_field_and_slider_and_adds_a_cmyk_swatch() {
    use egui_kittest::kittest::Queryable;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 200, 200], "shape": "rectangle"})).unwrap();
    app.run("object.color", json!({"color":designcraft_color::Color::from_hex("#7c1315").unwrap(),"target":"fill"})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false})));
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.run_steps(3);
    // R at first: R up the slider, B across and G up the field.
    let _ = h.get_by_label("RGB Color Space View");
    let field = h.get_by_label("Color field").rect();
    crate::test_window::click_at(&mut h, egui::pos2(field.right() - 1.0, field.top() + 1.0));
    h.run_steps(2);
    let p = picked_of(h.state().app.ui.dialog.as_ref().unwrap());
    assert!((p.rgb[0] - 124.0 / 255.0).abs() < 0.01 && p.rgb[1] > 0.97 && p.rgb[2] > 0.97, "{p:?}: R kept, G and B full");
    // The slider sets R alone.
    let slider = h.get_by_label("Color slider").rect();
    crate::test_window::click_at(&mut h, egui::pos2(slider.center().x, slider.bottom() - 1.0));
    h.run_steps(2);
    let p = picked_of(h.state().app.ui.dialog.as_ref().unwrap());
    assert!(p.rgb[0] < 0.02 && p.rgb[1] > 0.97, "{p:?}");
    // Hue on the slider: the field is saturation across, brightness up.
    store_picked(h.state_mut().app.ui.dialog.as_mut().unwrap(), &Picked::from_rgb([124.0 / 255.0, 19.0 / 255.0, 21.0 / 255.0], 0.0));
    h.state_mut().app.ui.dialog.as_mut().unwrap().fields.insert("component".into(), json!("h"));
    h.run_steps(2);
    crate::test_window::click_at(&mut h, egui::pos2(field.left() + 1.0, field.top() + 1.0));
    h.run_steps(2);
    let p = picked_of(h.state().app.ui.dialog.as_ref().unwrap());
    assert!(p.hsb[1] < 0.02 && p.hsb[2] > 0.98 && (p.hsb[0] - 359.0).abs() < 2.0, "{p:?}: no saturation, full brightness, the hue kept");
    // Lab shows its own view.
    h.state_mut().app.ui.dialog.as_mut().unwrap().fields.insert("component".into(), json!("l"));
    h.run_steps(2);
    let _ = h.get_by_label("Lab Color Space View");
    // Add CMYK Swatch adds the colour as a CMYK swatch; OK applies it.
    store_picked(h.state_mut().app.ui.dialog.as_mut().unwrap(), &Picked::from_rgb([124.0 / 255.0, 19.0 / 255.0, 21.0 / 255.0], 0.0));
    h.run_steps(2);
    let before = h.state().app.session.active().unwrap().doc.swatches.len();
    h.get_by_label("Add CMYK Swatch").click();
    h.run_steps(3);
    let doc = &h.state().app.session.active().unwrap().doc;
    assert_eq!(doc.swatches.len(), before + 1);
    assert!(matches!(
        doc.swatches.last().unwrap().value,
        designcraft_color::swatch::SwatchValue::Color { color: designcraft_color::Color::Cmyk { .. }, .. }
    ));
    // The percentages the C/M/Y/K fields show, exactly (not the colour converted back).
    h.state_mut().app.ui.dialog.as_mut().unwrap().fields.insert("cmyk".into(), json!([0.0, 50.0, 100.0, 0.0]));
    h.run_steps(2);
    h.get_by_label("Add CMYK Swatch").click();
    h.run_steps(3);
    let doc = &h.state().app.session.active().unwrap().doc;
    let designcraft_color::swatch::SwatchValue::Color { color: designcraft_color::Color::Cmyk { c, m, y, k }, .. } =
        doc.swatches.last().unwrap().value
    else {
        panic!("a CMYK swatch")
    };
    assert_eq!([c, m, y, k].map(|v| (v * 100.0).round()), [0.0, 50.0, 100.0, 0.0]);
    // Its own OK, at the top right, applies it.
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().app.ui.dialog.is_none(), "OK closes it");
    let st = h.state().app.session.active().unwrap();
    let id = st.selection.items[0];
    let fill = st.doc.item(id).unwrap().fill.swatch.clone();
    assert_eq!(st.doc.resolve_color(&fill, 1.0).unwrap().to_hex(), "#7c1315");
}

/// The Color Picker reopens on the component it was left on, and the choice survives the
/// preferences file; an opener that names a component still gets it.
#[test]
fn the_color_picker_remembers_its_component() {
    use egui_kittest::kittest::Queryable;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 200, 200], "shape": "rectangle"})).unwrap();
    assert_eq!(app.ui.color_picker_component, "r", "R at first, as before");
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false})));
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.run_steps(3);
    assert_eq!(h.state().app.ui.dialog.as_ref().unwrap().s("component"), "r");
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, "H:").click();
    h.run_steps(2);
    assert_eq!(h.state().app.ui.dialog.as_ref().unwrap().s("component"), "h");
    assert_eq!(h.state().app.ui.color_picker_component, "h", "the choice is kept outside the dialog");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.state().app.ui.dialog.is_none());
    // Reopened: H, not R.
    h.state_mut().app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false})));
    h.run_steps(3);
    assert_eq!(h.state().app.ui.dialog.as_ref().unwrap().s("component"), "h");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    // An opener's own choice wins.
    h.state_mut().app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false, "component": "l"})));
    h.run_steps(3);
    assert_eq!(h.state().app.ui.dialog.as_ref().unwrap().s("component"), "l");
    // Saved with the preferences, and read back; a file without it is R.
    let saved = serde_json::to_vec(&h.state().app.ui).unwrap();
    assert_eq!(crate::UiState::from_preferences_json(&saved).unwrap().color_picker_component, "h");
    assert_eq!(crate::UiState::from_preferences_json(b"{}").unwrap().color_picker_component, "r");
}

#[test]
fn create_guides_dialog_covers_the_spread_in_view() {
    let mut app = facing_app(6);
    // As in InDesign, both pages of the facing spread in view get the guides.
    crate::canvas::go_to_page(&mut app, 1);
    crate::menus::activate(&mut app, "layout.createGuides", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("target"), "spread");
    ctl(&mut app, "ui.dialog.set", json!({"field": "columns", "value": "2"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert_eq!(guide_counts(&app), vec![0, 2, 2, 0, 0, 0]);
    // "This page" narrows them to the page in view.
    crate::canvas::go_to_page(&mut app, 4);
    crate::menus::activate(&mut app, "layout.createGuides", &Value::Null);
    ctl(&mut app, "ui.dialog.set", json!({"field": "columns", "value": "3"}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "target", "value": "page"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert_eq!(guide_counts(&app), vec![0, 2, 2, 0, 4, 0]);
}

#[test]
fn go_to_row_dialog_selects_the_row_and_shows_its_page() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
    let a = app.run("frame.create", json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
    let b = app.run("frame.create", json!({"spread": 1, "rect": [72, 72, 400, 600], "content": "unassigned"})).unwrap();
    app.run("text.thread", json!({"from": a["id"], "to": b["id"]})).unwrap();
    app.run("text.select", json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("table.insert", json!({"rows": 20, "cols": 2, "headerRows": 1})).unwrap();
    for row in 0..21 {
        app.run("table.setRowHeight", json!({"row": row, "height": 20, "mode": "exactly"})).unwrap();
    }
    app.run("table.select", json!({"rows": [2, 2]})).unwrap();
    crate::canvas::go_to_page(&mut app, 0);
    crate::menus::activate(&mut app, "table.goToRow", &Value::Null);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(d.id, "goToRow");
    assert_eq!((d.s("section"), d.s("row")), ("body".to_string(), "2".to_string()), "it opens on the selected row");
    assert!(d.b("hasHeader") && !d.b("hasFooter"));
    // A row that is not a whole number keeps the dialog open with the reason, and the view stays.
    ctl(&mut app, "ui.dialog.set", json!({"field": "row", "value": "x"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], false);
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == "goToRow" && d.fields.contains_key("status")));
    assert_eq!(crate::canvas::current_page(&app), Some(0));
    ctl(&mut app, "ui.dialog.set", json!({"field": "row", "value": "20"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert!(app.ui.dialog.is_none());
    let range = app.session.active().unwrap().selection.cells.unwrap().range;
    assert_eq!((range.r0, range.r1, range.c0, range.c1), (20, 20, 0, 1));
    assert_eq!(crate::canvas::current_page(&app), Some(1), "the view goes to the page that shows the row");
}

/// Go to Row's OK scrolls the row to the middle of the view at the same zoom: a row off screen on the
/// page in view, and a row on another page away from that page's center.
#[test]
fn go_to_row_dialog_scrolls_the_row_to_the_middle_of_the_view() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
    let a = app.run("frame.create", json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
    let b = app.run("frame.create", json!({"spread": 1, "rect": [72, 72, 400, 600], "content": "unassigned"})).unwrap();
    app.run("text.thread", json!({"from": a["id"], "to": b["id"]})).unwrap();
    app.run("text.select", json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("table.insert", json!({"rows": 20, "cols": 2, "headerRows": 1})).unwrap();
    for row in 0..21 {
        app.run("table.setRowHeight", json!({"row": row, "height": 20, "mode": "exactly"})).unwrap();
    }
    app.run("table.select", json!({"rows": [1, 1]})).unwrap();
    crate::canvas::go_to_page(&mut app, 0);
    crate::canvas::set_zoom(&mut app, 4.0);
    // The row's middle and the view's middle, from top to bottom, on the canvas.
    let middles = |app: &mut DesignApp, row: u64| {
        let r = app.run("table.goToRow", json!({"row": row})).unwrap();
        let spread: designcraft_doc::SpreadRef = serde_json::from_value(r["spread"].clone()).unwrap();
        let n: Vec<f64> = r["rowBounds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let st = app.session.active().unwrap();
        let slot = designcraft_tools::CanvasLayout::new(&st.doc, false).slot(spread).unwrap().xf;
        let row_y = slot.transform_rect_bbox(designcraft_geom::Rect::new(n[0], n[1], n[2], n[3])).center().y;
        let (v, rect) = (app.view().unwrap(), app.canvas_rect.unwrap());
        (row_y, v.origin.y + rect.height() as f64 / 2.0 / v.zoom)
    };
    let x = app.view().unwrap().origin.x;
    for row in ["3", "20"] {
        crate::menus::activate(&mut app, "table.goToRow", &Value::Null);
        ctl(&mut app, "ui.dialog.set", json!({"field": "row", "value": row}));
        assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
        let (row_y, view_y) = middles(&mut app, row.parse().unwrap());
        assert!((row_y - view_y).abs() < 0.5, "row {row} is in the middle of the view: {row_y} against {view_y}");
        let v = app.view().unwrap();
        assert!((v.zoom - 4.0).abs() < 1e-9, "the zoom stays");
        assert!((v.origin.x - x).abs() < 1e-9, "the row was in view across, so the view does not scroll sideways");
    }
    assert_eq!(crate::canvas::current_page(&app), Some(1));
}

/// Go to Row's OK goes to the row of the table in the document the dialog was opened for, even
/// when another document became active meanwhile; when that document has closed, nothing is selected.
#[test]
fn go_to_row_dialog_goes_to_the_document_it_was_opened_for() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let table_doc = |app: &mut DesignApp, title: &str| {
        app.run("file.new", json!({"title": title})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        app.run("table.insert", json!({"rows": 3, "cols": 2})).unwrap();
    };
    table_doc(&mut app, "first");
    crate::menus::activate(&mut app, "table.goToRow", &Value::Null);
    table_doc(&mut app, "second");
    setup_fields(&mut app, json!({"row": "3"}));
    confirm(&mut app).unwrap();
    let active = app.session.active().unwrap();
    assert_eq!(active.doc.title, "first", "the dialog's document becomes active");
    assert_eq!(active.selection.cells.map(|c| (c.range.r0, c.range.r1)), Some((2, 2)));
    let second = app.session.documents().iter().find(|d| d.doc.title == "second").unwrap();
    assert!(second.selection.cells.is_none(), "the other document's selection stays");

    crate::menus::activate(&mut app, "table.goToRow", &Value::Null);
    app.run("file.close", json!({})).unwrap();
    let before = app.session.active().unwrap().selection.clone();
    setup_fields(&mut app, json!({"row": "1"}));
    assert_eq!(confirm(&mut app), Ok(Value::Null));
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.session.active().unwrap().selection, before, "the dialog's document closed");
}

#[test]
fn parent_dialogs_cover_both_pages_of_the_parent_spread_by_default() {
    let mut app = facing_app(4);
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    crate::menus::activate(&mut app, "layout.marginsAndColumns", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("target"), "spread");
    for k in ["marginTop", "marginBottom", "marginInside", "marginOutside"] {
        ctl(&mut app, "ui.dialog.set", json!({"field": k, "value": "20 pt"}));
    }
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    crate::menus::activate(&mut app, "layout.createGuides", &Value::Null);
    ctl(&mut app, "ui.dialog.set", json!({"field": "columns", "value": "2"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    let doc = &app.session.active().unwrap().doc;
    for pg in &doc.parents[0].pages {
        assert_eq!((pg.margins.top, pg.margins.outside, pg.guides.len()), (20.0, 20.0, 2));
    }
    // Every document page shows the parent's guides.
    assert!((0..doc.page_count()).all(|abs| doc.inherited_guides(abs).len() == 2));
}

#[test]
fn other_dialogs_keep_reading_bare_numbers_as_picas() {
    let mut app = facing_app(2);
    app.run("document.preferences", json!({"horizontalUnits": "millimeters"})).unwrap();
    app.ui.dialog = Some(Dialog::new("newDocument", json!({"width": "15"})));
    assert_eq!(app.ui.dialog.as_ref().unwrap().m("width"), Some(180.0));
}
#[test]
fn character_style_options_set_the_digits() {
    let mut app = styled_app();
    ctl(&mut app, "ui.dialog.open", json!({"id": "characterStyleOptions", "fields": {"name": "Emphasis"}}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "c.digits", "value": "farsi"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert_eq!(char_style(&app, "Emphasis").unwrap().chars.digits, Some(designcraft_doc::Digits::Farsi));
}

#[test]
fn import_warning_show_selects_the_frame_it_is_about() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
    app.run("selection.set", json!({"ids": []})).unwrap();
    let lines = json!([
        {"text": "a table of 2 rows was read as 1", "item": null},
        {"text": "story 30892: text orientation of its frames is not known or differs; written as horizontal", "item": f["id"]},
    ]);
    app.ui.dialog = Some(Dialog::new("alert", json!({"title": "Import Warnings", "file": "book.indd", "message": "", "lines": lines})));
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("import_warning_show_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    // Only the warning that names a frame offers Show.
    assert_eq!(h.query_all_by_label("Show").count(), 1);
    h.get_by_label("Show").click();
    h.run_steps(3);
    let app = h.state();
    assert!(app.ui.dialog.is_none(), "Show closes the warnings");
    assert_eq!(app.session.doc().unwrap().selection.items, vec![designcraft_doc::ItemId(f["id"].as_u64().unwrap())]);
}

/// Replace the text of the field beside the `nth` label `label` (on its row, to its right) with
/// `new`, and leave the field.
fn retype_beside(h: &mut egui_kittest::Harness<'static, crate::test_window::Window>, label: &str, nth: usize, new: &str) {
    use egui_kittest::kittest::Queryable;
    let l = h.get_all_by_label(label).nth(nth).unwrap_or_else(|| panic!("no label {label} #{nth}")).rect();
    let field = h
        .get_all_by(|n| n.role() == egui::accesskit::Role::TextInput)
        .map(|n| n.rect())
        .filter(|r| r.center().x > l.max.x && (r.center().y - l.center().y).abs() < l.height().max(8.0))
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap_or_else(|| panic!("no field beside {label} #{nth}"))
        .center();
    crate::test_window::click_at(h, field);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(new.into()));
    h.run_steps(1);
    // Tab leaves the field (Enter would be the dialog's OK).
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// The dialog's "Make all settings the same" links, in reading order: the Properties panel's
/// own links (its Text Frame insets, with a caret in a frame) are to the right of its Quick
/// Actions heading's left edge and are left out.
fn dialog_links(h: &egui_kittest::Harness<'static, crate::test_window::Window>) -> Vec<egui::Rect> {
    use egui_kittest::kittest::Queryable;
    let panel_left = h.query_by_label("Quick Actions").map_or(f32::INFINITY, |n| n.rect().left());
    h.get_all_by_label("Make all settings the same").map(|n| n.rect()).filter(|r| r.center().x < panel_left).collect()
}

/// The course's chapter 40: Paragraph Border's four weights are linked as InDesign's, so a
/// side typed in sets all four; with the link off ("Make all settings the same") a side is set
/// alone, as the lesson gives the border only a thick left side. The corners link the same way.
#[test]
fn paragraph_border_sides_and_corners_link_as_indesigns() {
    let (app, _) = ruled_paragraph();
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.state_mut().app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "border", "p.borderOn": true})));
    h.run_steps(4);
    let field = |h: &egui_kittest::Harness<'static, crate::test_window::Window>, key: &str| {
        h.state().app.ui.dialog.as_ref().and_then(|d| d.fields.get(&format!("p.{key}")).cloned()).unwrap_or_default()
    };
    // The four weights start the same, so linked: Top sets them all.
    retype_beside(&mut h, "Top:", 0, "3");
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 3.0, 3.0, 3.0]));
    // Unlinked, Left alone takes 10 pt.
    // The link of the weights (0), corners (1) or offsets (2), where it is now: the dialog
    // scrolls as fields take focus.
    let link = |h: &egui_kittest::Harness<'static, crate::test_window::Window>, n: usize| {
        let links = dialog_links(h);
        assert_eq!(links.len(), 3, "weights, corners and offsets each have a link");
        links[n].center()
    };
    let at = link(&h, 0);
    crate::test_window::click_at(&mut h, at);
    retype_beside(&mut h, "Left:", 0, "10");
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 10.0, 3.0, 3.0]));
    // Linked again, the four take Top's weight; unlinked once more for the thick left side.
    let at = link(&h, 0);
    crate::test_window::click_at(&mut h, at);
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 3.0, 3.0, 3.0]));
    let at = link(&h, 0);
    crate::test_window::click_at(&mut h, at);
    retype_beside(&mut h, "Left:", 0, "10");
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 10.0, 3.0, 3.0]));
    // The corners start the same too: Top Left's size goes to all four.
    retype_beside(&mut h, "Top Left Corner", 0, "0p4");
    let corners = field(&h, "borderCorners");
    assert!((0..4).all(|i| corners[i]["size"] == json!(4.0)), "{corners}");
    // Unlinked, Top Right alone takes 0p8; linked again, all four take Top Left's 4 pt.
    let at = link(&h, 1);
    crate::test_window::click_at(&mut h, at);
    retype_beside(&mut h, "Top Right Corner", 0, "0p8");
    assert_eq!(field(&h, "borderCorners")[1]["size"], json!(8.0));
    assert_eq!(field(&h, "borderCorners")[0]["size"], json!(4.0));
    let at = link(&h, 1);
    crate::test_window::click_at(&mut h, at);
    let corners = field(&h, "borderCorners");
    assert!((0..4).all(|i| corners[i] == corners[0] && corners[i]["size"] == json!(4.0)), "{corners}");
    confirm(&mut h.state_mut().app).unwrap();
    let style = h.state().app.session.doc().unwrap().doc.styles.para("Ruled Child").cloned().unwrap();
    assert_eq!(style.para.border_weights, Some([3.0, 10.0, 3.0, 3.0]));
}

/// The course's chapter 41: Paragraph Shading as InDesign's. The page is headed with its name;
/// the tint has Overprint beside it; the corners are a two-by-two grid whose shape menus show
/// the shapes. The lesson rounds the top two corners at 10 pt, unlinked, and moves the
/// offsets.
#[test]
fn paragraph_shading_page_is_laid_out_as_indesigns() {
    use designcraft_geom::corners::CornerShape;
    use egui_kittest::kittest::Queryable;
    let (app, _) = ruled_paragraph();
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.state_mut().app.ui.dialog =
        Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "shading", "p.shadingOn": true})));
    h.run_steps(4);
    let field = |h: &egui_kittest::Harness<'static, crate::test_window::Window>, key: &str| {
        h.state().app.ui.dialog.as_ref().and_then(|d| d.fields.get(&format!("p.{key}")).cloned()).unwrap_or_default()
    };
    assert!(h.get_all_by_label("Paragraph Shading").count() >= 2, "the section list and the page's heading");
    h.get_by_label("Overprint").click();
    h.run_steps(2);
    assert_eq!(field(&h, "shadingOverprint"), json!(true));
    // The corners' link (0) and the offsets' (1).
    let link = |h: &egui_kittest::Harness<'static, crate::test_window::Window>, n: usize| {
        let links = dialog_links(h);
        assert_eq!(links.len(), 2, "corners and offsets each have a link");
        links[n].center()
    };
    let at = link(&h, 0);
    crate::test_window::click_at(&mut h, at);
    for (corner, nth) in [("Top Left Corner", 0), ("Top Right Corner", 1)] {
        retype_beside(&mut h, corner, 0, "10 pt");
        h.get_all_by_label("Corner Shape").nth(nth).unwrap().click();
        h.run_steps(2);
        h.get_by_label("Rounded").click();
        h.run_steps(2);
    }
    let corners: [designcraft_geom::corners::Corner; 4] = serde_json::from_value(field(&h, "shadingCorners")).unwrap();
    assert_eq!(
        corners.map(|c| (c.shape, c.size)),
        [(CornerShape::Rounded, 10.0), (CornerShape::Rounded, 10.0), (CornerShape::None, 0.0), (CornerShape::None, 0.0)]
    );
    // The offsets, unlinked: Top alone.
    let at = link(&h, 1);
    crate::test_window::click_at(&mut h, at);
    retype_beside(&mut h, "Top:", 0, "3 pt");
    assert_eq!(field(&h, "shadingOffsets"), json!([3.0, 0.0, 0.0, 0.0]));
    confirm(&mut h.state_mut().app).unwrap();
    let style = h.state().app.session.doc().unwrap().doc.styles.para("Ruled Child").cloned().unwrap();
    assert_eq!((style.para.shading_on, style.para.shading_overprint), (Some(true), Some(true)));
    assert_eq!(style.para.shading_corners.map(|c| c[1].shape), Some(CornerShape::Rounded));
}

/// Paragraph Rules › Color offers Text Color above the swatches, so a rule set to a swatch can
/// go back to it; Gap Color lists only swatches.
#[test]
fn the_rule_colour_menu_offers_text_color() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let menu = |ctx: &egui::Context, text: Option<&str>, click: Option<egui::Pos2>| {
        let mut picked = None;
        let mut labels = Vec::new();
        let mut events = Vec::new();
        if let Some(pos) = click {
            events.push(egui::Event::PointerMoved(pos));
            events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
            events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        }
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            picked = swatch_menu_with(ui, &doc, "m", "[Black]", 130.0, text);
        });
        out.textures_delta.clear();
        for s in out.shapes {
            if let egui::Shape::Text(t) = s.shape {
                labels.push((t.galley.job.text.clone(), t.visual_bounding_rect().center()));
            }
        }
        (picked, labels)
    };
    for text in [Some("Text Color"), None] {
        let ctx = egui::Context::default();
        let (_, labels) = menu(&ctx, text, None);
        let combo = labels.iter().find(|(t, _)| t == "[Black]").unwrap().1;
        menu(&ctx, text, Some(combo));
        let (_, labels) = menu(&ctx, text, None);
        let item = labels.iter().find(|(t, _)| t == "Text Color").map(|l| l.1);
        assert_eq!(item.is_some(), text.is_some(), "{labels:?}");
        if let Some(pos) = item {
            let (picked, _) = menu(&ctx, text, Some(pos));
            assert_eq!(picked.as_deref(), Some(designcraft_doc::TEXT_COLOR));
        }
    }
}

/// The course's chapter 20: a paragraph style's rule below becomes wavy, 3 pt, with a gap
/// colour, from Paragraph Rules › Type and Gap Color.
#[test]
fn paragraph_style_rules_take_a_type_and_a_gap_colour() {
    let (mut app, _) = ruled_paragraph();
    let ctx = egui::Context::default();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "rules", "rule": "ruleBelow"})));
    draw(&mut app, &ctx);
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("p.ruleBelow.type".into(), json!({"kind": "wavy"}));
        d.fields.insert("p.ruleBelow.weight".into(), json!(3.0));
        d.fields.insert("p.ruleBelow.gapColor".into(), json!("[Paper]"));
    }
    draw(&mut app, &ctx);
    confirm(&mut app).unwrap();
    let r = app.session.doc().unwrap().doc.styles.resolve_para_style("Ruled Child").0.rule_below;
    assert_eq!((r.kind, r.weight, r.gap_color.as_str()), (designcraft_doc::StrokeType::Wavy, 3.0, "[Paper]"));
}

/// A rule's Gap Tint shows 100% at its default (the rule's JSON leaves a full gap tint out).
#[test]
fn a_rules_default_gap_tint_shows_100() {
    use egui_kittest::kittest::Queryable;
    let (mut app, _) = ruled_paragraph();
    app.run(
        "style.paragraph.edit",
        json!({"name": "Ruled Child", "para": {"ruleBelow": {"type": {"kind": "dashed", "pattern": [4.0, 2.0]}, "gapColor": "[Paper]"}}}),
    )
    .unwrap();
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 900.0));
    h.state_mut().app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "rules", "rule": "ruleBelow"})));
    h.run_steps(4);
    let label = h.get_by_label("Gap Tint:").rect();
    let field = h
        .get_all_by(|n| n.role() == egui::accesskit::Role::TextInput)
        .filter(|n| n.rect().center().x > label.max.x && (n.rect().center().y - label.center().y).abs() < 8.0)
        .min_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .and_then(|n| n.value());
    assert_eq!(field.as_deref(), Some("100%"));
}

/// The course's chapter 20: the "Recipe Categories" title formatted on the page (size, All
/// Caps, tracking, space after), then New Paragraph Style from it: the dialog starts from the
/// text, and with Apply Style to Selection the paragraph takes the new style. Next Style and
/// Reset To Base are set from General.
#[test]
fn a_new_paragraph_style_starts_from_the_selected_text() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "Egg Recipes\rBoil them."})).unwrap();
    app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 11})).unwrap();
    app.run("type.char", json!({"attrs": {"size": 20, "capitalization": "allCaps", "tracking": 50}})).unwrap();
    app.run("type.para", json!({"attrs": {"spaceAfter": 6}})).unwrap();
    open_new_style(&mut app, true);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!(
        (d.fields["c.size"].clone(), d.fields["c.capitalization"].clone(), d.fields["p.spaceAfter"].clone()),
        (json!(20.0), json!("allCaps"), json!(6.0))
    );
    assert!(d.b("apply") && !d.fields.contains_key("c.fontFamily"), "only what differs from [No Paragraph Style]");
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("rename".into(), json!("Recipe Categories"));
        d.fields.insert("nextStyle".into(), json!(designcraft_doc::BASIC_PARAGRAPH));
    }
    confirm(&mut app).unwrap();
    let a = app.run("type.selectionAttrs", json!({})).unwrap();
    assert_eq!(a["paragraphStyle"], "Recipe Categories", "applied to the selection");
    assert_eq!(a["paraOverrides"].as_u64().unwrap_or(0) + a["charOverrides"].as_u64().unwrap_or(0), 0);
    let style = |app: &DesignApp| app.session.doc().unwrap().doc.styles.para("Recipe Categories").cloned().unwrap();
    assert_eq!(style(&app).next_style.as_deref(), Some(designcraft_doc::BASIC_PARAGRAPH));
    assert_eq!(style(&app).chars.size, Some(20.0));
    // Reset To Base: the style keeps nothing of its own, apart from the edits made then.
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Recipe Categories", "basedOn": designcraft_doc::BASIC_PARAGRAPH})));
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("resetToBase".into(), json!(true));
        d.fields.insert("c.tracking".into(), json!(10.0));
    }
    confirm(&mut app).unwrap();
    let s = style(&app);
    assert_eq!((s.chars.size, s.chars.tracking, s.para.space_after), (None, Some(10.0), None), "{s:?}");
    assert_eq!(s.based_on.as_deref(), Some(designcraft_doc::BASIC_PARAGRAPH));
}

/// The course's chapter 22: "eggs" made bold and red on the page, then New Character Style
/// from it. The dialog is titled as InDesign's, starts from what the text has of its own
/// over its paragraph style ("[None] + Bold + color"), and Apply Style to Selection gives the
/// text the style, with no override left.
#[test]
fn a_new_character_style_starts_from_the_selected_text() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "Drop eggs into boiling water."})).unwrap();
    app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 29})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Recipe", "chars": {"size": 14}})).unwrap();
    app.run("style.paragraph.apply", json!({"name": "Recipe"})).unwrap();
    app.run("text.select", json!({"story": f["story"], "anchor": 5, "focus": 9})).unwrap();
    app.run("type.char", json!({"attrs": {"fontStyle": "Bold", "fill": "C=15 M=100 Y=100 K=0"}})).unwrap();
    open_new_style(&mut app, false);
    let d = app.ui.dialog.clone().unwrap();
    assert_eq!((d.fields["c.fontStyle"].clone(), d.fields["c.fill"].clone()), (json!("Bold"), json!("C=15 M=100 Y=100 K=0")));
    assert!(d.b("apply"));
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("new_character_style_test_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    for l in ["New Character Style", "Apply Style to Selection"] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    let app = h.state_mut();
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("rename".into(), json!("eggs"));
    }
    confirm(app).unwrap();
    let style = app.session.doc().unwrap().doc.styles.char_style("eggs").cloned().unwrap();
    assert_eq!((style.chars.font_style.as_deref(), style.chars.fill.as_deref()), (Some("Bold"), Some("C=15 M=100 Y=100 K=0")));
    assert_eq!(style.chars.size, None, "the size is the paragraph style's, not the text's own");
    let a = app.run("type.selectionAttrs", json!({})).unwrap();
    assert_eq!((a["characterStyle"].clone(), a["charOverrides"].clone()), (json!("eggs"), json!(0)), "applied to the selection");
}

/// A Based On changed in the dialog (without Reset To Base) is what the fields are checked
/// against: the style's own settings over the new parent.
#[test]
fn a_changed_based_on_is_what_the_fields_are_checked_against() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Loose", "para": {"wordSpaceMin": 1.2, "wordSpaceDesired": 1.3}})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Child", "basedOn": "Loose"})).unwrap();
    let mut d = Dialog::new("paragraphStyleOptions", json!({"name": "Child"}));
    d.fields.insert("p.wordSpaceDesired".into(), json!(1.0));
    assert!(check_paragraph_style_justification(&app, &d).is_err(), "below Loose's minimum");
    d.fields.insert("basedOn".into(), json!(designcraft_doc::BASIC_PARAGRAPH));
    assert_eq!(check_paragraph_style_justification(&app, &d), Ok(()), "[Basic Paragraph]'s minimum is lower");
}

/// With Reset To Base, the justification fields are checked against the base style (the
/// style's own minimum no longer applies), and Preview shows the reset on the page.
#[test]
fn reset_to_base_checks_and_previews_against_the_base() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "Loose words"})).unwrap();
    app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 5})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Loose", "basedOn": designcraft_doc::BASIC_PARAGRAPH, "para": {"wordSpaceMin": 1.2, "wordSpaceDesired": 1.3}, "chars": {"size": 30}}))
        .unwrap();
    app.run("style.paragraph.apply", json!({"name": "Loose"})).unwrap();
    let mut d = Dialog::new("paragraphStyleOptions", json!({"name": "Loose"}));
    d.fields.insert("p.wordSpaceDesired".into(), json!(1.1));
    assert!(check_paragraph_style_justification(&app, &d).is_err(), "below the style's own minimum");
    d.fields.insert("resetToBase".into(), json!(true));
    assert_eq!(check_paragraph_style_justification(&app, &d), Ok(()), "the base's minimum is 100%");
    d.fields.insert("preview".into(), json!(true));
    style_options_preview(&mut app, &mut d);
    assert_eq!(d.fields[PREVIEWED]["resetToBase"], true);
    let size = app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["size"].clone();
    assert_eq!(size, json!(12.0), "the page shows the style reset to its base");
    app.session.cancel_interaction();
}

/// The course's chapter 22: Find/Change › Change Format. "eggs", case sensitive, nothing in
/// Change to; Change Format Settings › Style Options sets Character Style "eggs", and the box
/// shows it (with Change to's ⓘ). Escape leaves the settings, not Find/Change. Change All
/// gives every lowercase "eggs" the style and keeps the words; the trash clears the format.
#[test]
fn find_change_gives_the_found_text_a_change_format() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let text = "Poached Eggs\nBreak eggs; cook until eggs are set.";
    let f = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": text})).unwrap();
    let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
    app.run("style.character.create", json!({"name": "eggs", "chars": {"fontStyle": "Bold"}})).unwrap();
    app.run("app.findChange", json!({})).unwrap();
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("find".into(), json!("eggs"));
        d.fields.insert("caseSensitive".into(), json!(true));
    }
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("change_format_test_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    const TIP: &str = "With a Change Format and nothing in Change to, the found text stays and is only formatted";
    assert!(h.query_by_label("Change Format:").is_some());
    assert!(h.query_by_label(TIP).is_none(), "no ⓘ without a Change Format");
    h.get_by_label("Specify attributes to change").click();
    h.run_steps(3);
    // Style Options is the section's name in the list and its heading.
    for l in ["Change Format Settings", "Style Options", "Basic Character Formats", "Character Color"] {
        assert!(h.query_all_by_label(l).next().is_some(), "{l}");
    }
    // Style Options › Character Style: eggs.
    h.get_all_by_value("[Any Style]").next().unwrap().click();
    h.run_steps(3);
    h.get_by_label("eggs").click();
    h.run_steps(3);
    h.get_all_by_label("  OK  ").last().unwrap().click();
    h.run_steps(3);
    let field = |h: &Harness<'_, DesignApp>, k: &str| h.state().ui.dialog.as_ref().unwrap().fields.get(k).cloned();
    assert_eq!((field(&h, CHANGE_FORMAT), field(&h, FORMAT_EDIT)), (Some(json!({"charStyle": "eggs"})), None));
    assert!(h.query_by_label("Character Style: eggs").is_some(), "the box shows it");
    assert!(h.query_by_label(TIP).is_some(), "Change to's ⓘ");
    // Escape closes Change Format Settings only, and keeps the Change Format.
    h.get_by_label("Specify attributes to change").click();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("findChange"));
    assert_eq!((field(&h, CHANGE_FORMAT), field(&h, FORMAT_EDIT)), (Some(json!({"charStyle": "eggs"})), None));
    // Change All: the words stay, every lowercase "eggs" has the style.
    h.get_by_label("Change All").click();
    h.run_steps(3);
    assert_eq!(field(&h, "status"), Some(json!("2 replacement(s) made")));
    let story = h.state().session.doc().unwrap().doc.story(sid).cloned().unwrap();
    assert_eq!(story.text, text);
    assert_eq!(
        [8, 19, 36].map(|at| story.format_after(at).style.clone()),
        [designcraft_doc::NO_CHAR_STYLE.to_string(), "eggs".into(), "eggs".into()]
    );
    // The trash clears it (the second: the first is the Find Format's).
    h.get_all_by_label("Clear specified attributes").nth(1).unwrap().click();
    h.run_steps(3);
    assert_eq!(field(&h, CHANGE_FORMAT), None);
    assert!(h.query_by_label(TIP).is_none());
}

/// What Change Format Settings sets goes to find.change: a paragraph style and character
/// attributes as well as a character style; the box sums them up.
#[test]
fn a_change_format_goes_with_change_all() {
    let mut d = Dialog::new("findChange", json!({"find": "cook"}));
    d.fields.insert(CHANGE_FORMAT.into(), json!({"charStyle": "eggs", "paraStyle": "Method", "chars": {"underline": true}}));
    let p = find_change_params(&d);
    assert_eq!((p["charStyle"].clone(), p["paraStyle"].clone(), p["attrs"].clone()), (json!("eggs"), json!("Method"), json!({"underline": true})));
    assert_eq!(format_summary("en", d.fields.get(CHANGE_FORMAT)), "Character Style: eggs + Paragraph Style: Method + Underline: on");
    assert!(find_change_params(&Dialog::new("findChange", json!({"find": "cook"}))).get("attrs").is_none());
    // A Find Format goes with every search.
    d.fields.insert(FIND_FORMAT.into(), json!({"paraStyle": "Method"}));
    assert_eq!(find_change_params(&d)["findFormat"], json!({"paraStyle": "Method"}));
}

/// Find/Change › Find Format, as InDesign's: Find Format Settings sets the character style the
/// found text must have, the box shows it with Find what's ⓘ, and Count counts only "eggs" in
/// it; with nothing in Find what, Find Next finds the text in the style; the first trash clears
/// it.
#[test]
fn find_format_finds_only_text_with_it() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "Break eggs; cook eggs."})).unwrap();
    app.run("style.character.create", json!({"name": "eggs", "chars": {"fontStyle": "Bold"}})).unwrap();
    app.run("text.select", json!({"story": f["story"], "anchor": 6, "focus": 10})).unwrap();
    app.run("style.character.apply", json!({"name": "eggs"})).unwrap();
    app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("app.findChange", json!({})).unwrap();
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("find".into(), json!("eggs"));
    }
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("find_format_test_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    const TIP: &str = "With a Find Format, only text that has it is found; with nothing in Find what, all text that has it";
    assert!(h.query_by_label("Find Format:").is_some() && h.query_by_label(TIP).is_none());
    h.get_by_label("Specify attributes to find").click();
    h.run_steps(3);
    assert!(h.query_by_label("Find Format Settings").is_some());
    h.get_all_by_value("[Any Style]").next().unwrap().click();
    h.run_steps(3);
    h.get_by_label("eggs").click();
    h.run_steps(3);
    h.get_all_by_label("  OK  ").last().unwrap().click();
    h.run_steps(3);
    let field = |h: &Harness<'_, DesignApp>, k: &str| h.state().ui.dialog.as_ref().unwrap().fields.get(k).cloned();
    assert_eq!((field(&h, FIND_FORMAT), field(&h, CHANGE_FORMAT)), (Some(json!({"charStyle": "eggs"})), None));
    assert!(h.query_by_label("Character Style: eggs").is_some() && h.query_by_label(TIP).is_some());
    h.get_by_label("Count").click();
    h.run_steps(3);
    assert_eq!(field(&h, "status"), Some(json!("1 match(es)")), "only the \"eggs\" in the style");
    // Nothing in Find what: the text in the style.
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("find".into(), json!(""));
    h.run_steps(2);
    h.get_by_label("Find Next").click();
    h.run_steps(3);
    let sel = h.state().session.doc().unwrap().selection.text.unwrap();
    assert_eq!(sel.range(), 6..10);
    // The first trash is the Find Format's.
    h.get_all_by_label("Clear specified attributes").next().unwrap().click();
    h.run_steps(3);
    assert_eq!(field(&h, FIND_FORMAT), None);
}

/// The course's chapter 26: Preferences › Interface as InDesign's. A Color Theme swatch shows
/// its theme at once and Cancel goes back; OK keeps the theme and the Tools panel's columns.
/// UI Size is in a UI Scaling section of its own.
#[test]
fn preferences_interface_sets_the_color_theme_and_tools_panel() {
    use crate::theme::Brightness;
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let opened = app.ui.brightness;
    let open = |app: &mut DesignApp| {
        app.run("app.preferences", json!({})).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("interface"));
    };
    open(&mut app);
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 760.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("prefs_interface_test_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    let swatch = |h: &Harness<'_, DesignApp>, name: &str| h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some(name)).click();
    for l in ["Appearance", "Color Theme:", "Panels", "Tools Panel:"] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    // A click shows the theme at once; Cancel goes back.
    swatch(&h, "Light");
    h.run_steps(3);
    assert_eq!(h.state().ui.brightness, Brightness::Light);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(h.state().ui.brightness, opened, "Cancel goes back to the theme Preferences opened with");
    // OK keeps the theme and the Tools panel's columns.
    open(h.state_mut());
    h.run_steps(3);
    swatch(&h, "Dark");
    h.run_steps(2);
    h.get_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Single Column")).click();
    h.run_steps(2);
    h.get_by_label("Double Column").click();
    h.run_steps(2);
    h.get_by_label("  OK  ").click();
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(h.state().ui.brightness, Brightness::Dark);
    assert!(h.state().ui.tools_double_column);
    // The same command the Window menu toggles, with an explicit state for Preferences.
    assert_eq!(h.state_mut().run("window.toolsDoubleColumn", json!({"on": false})).unwrap(), json!(false));
    assert_eq!(h.state_mut().run("window.toolsDoubleColumn", json!({"on": false})).unwrap(), json!(false), "set, not toggled");
    assert_eq!(h.state_mut().run("window.toolsDoubleColumn", json!({})).unwrap(), json!(true), "toggled without `on`");
    // UI Size has a section of its own.
    open(h.state_mut());
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("uiScaling"));
    h.run_steps(3);
    assert!(h.query_by_label("UI Size:").is_some());
}

/// With no document open, Preferences has Units & Increments, as InDesign's: OK keeps them
/// for new documents, and New Document opens in them (Lollo's inches, set once).
#[test]
fn preferences_with_no_document_set_the_units_of_new_documents() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    crate::menus::activate(&mut app, "app.preferences", &Value::Null);
    let mut d = app.ui.dialog.take().expect("Preferences");
    assert!(d.b("defaults"), "for new documents");
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    app.ui.dialog = Some(d.clone());
    let mut labels = vec![];
    for _ in 0..3 {
        labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    assert!(labels.iter().any(|(t, _, _)| t == "Units & Increments"), "listed with no document: {labels:?}");
    d.fields.insert("horizontalUnits".into(), json!("inches"));
    d.fields.insert("verticalUnits".into(), json!("inches"));
    d.fields.insert("keyboardIncrement".into(), json!("0.5 pt"));
    app.ui.dialog = Some(d);
    confirm(&mut app).unwrap();
    let du = app.session.prefs.default_units;
    assert_eq!((du.horizontal_units, du.vertical_units, du.keyboard_increment), (Unit::Inches, Unit::Inches, 0.5));
    assert!(app.session.active().is_none(), "no document made");
    // A Cursor Key of 0 or text that isn't a measure is refused, keeping the dialog open and
    // the saved values, the other preferences' too; a Kerning/Tracking of 0.5 is kept as it is.
    let scale = app.session.prefs.scale_strokes;
    for bad in [json!({"keyboardIncrement": "0 pt"}), json!({"keyboardIncrement": "wide"}), json!({"kerningIncrement": "lots"})] {
        let mut d = Dialog::new("preferences", json!({"defaults": true, "horizontalUnits": "inches", "scaleStrokes": !scale}));
        for (k, v) in bad.as_object().unwrap() {
            d.fields.insert(k.clone(), v.clone());
        }
        app.ui.dialog = Some(d);
        assert!(confirm(&mut app).is_err(), "{bad}");
        assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == "preferences"), "still open: {bad}");
        assert_eq!(app.session.prefs.default_units.keyboard_increment, 0.5, "{bad}");
        assert_eq!(app.session.prefs.scale_strokes, scale, "no other preference saved: {bad}");
    }
    app.ui.dialog = Some(Dialog::new("preferences", json!({"defaults": true, "horizontalUnits": "inches", "kerningIncrement": "0.5"})));
    confirm(&mut app).unwrap();
    assert_eq!(app.session.prefs.default_units.kerning_increment, 0.5, "not rounded up to 1");
    // New Document opens in inches, and the document it makes has inch rulers.
    crate::menus::activate(&mut app, "app.newDocumentDialog", &Value::Null);
    let nd = app.ui.dialog.clone().expect("New Document");
    assert_eq!(nd.fields["units"], json!("inches"));
    assert_eq!(nd.s("width"), designcraft_geom::format_measure(612.0, Unit::Inches));
    confirm(&mut app).unwrap();
    let st = &app.session.doc().unwrap().doc.settings;
    assert_eq!((st.horizontal_units, st.vertical_units, st.keyboard_increment), (Unit::Inches, Unit::Inches, 0.5));
    // With the document open, Preferences edits that document's units, not the defaults.
    crate::menus::activate(&mut app, "app.preferences", &Value::Null);
    assert!(!app.ui.dialog.as_ref().unwrap().b("defaults"));
}

/// Preferences › File Handling shows the number of recent items as a whole number, as
/// InDesign's does ("20"; it read "20.0").
#[test]
fn file_handling_shows_the_recent_items_count_as_a_whole_number() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("app.preferences", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("files"));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Number of Recent Items to Display:");
    let count = app.ui.dialog.as_ref().unwrap().n("recentFilesMax").unwrap();
    assert_eq!(count, 20.0, "InDesign's default");
    visible_label(&labels, screen, &format!("{count}"));
    assert!(!labels.iter().any(|(t, _, _)| t.trim() == format!("{count:.1}")), "no decimal shown");
}

/// Collapsing advanced TOC controls changes visibility without discarding their values.
#[test]
fn toc_more_options_preserves_hidden_settings() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    open_toc(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert(
        "included".into(),
        json!([{
            "style": "Headline", "level": 3, "separator": " ^t", "pageNumber": "before",
            "pageNumberStyle": "Accent", "separatorStyle": "Emphasis", "sort": true
        }]),
    );
    let before = toc_params(&app, app.ui.dialog.as_ref().unwrap());
    let revision = app.session.doc().unwrap().revision;
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Between Entry and Number:");
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Fewer Options").center());
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    assert!(!labels.iter().any(|(text, _, _)| text == "Between Entry and Number:"));
    visible_label(&labels, screen, "Entry Style:");
    assert_eq!(toc_params(&app, app.ui.dialog.as_ref().unwrap()), before);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "More Options").center());
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Between Entry and Number:");
    assert_eq!(toc_params(&app, app.ui.dialog.as_ref().unwrap()), before);
    assert_eq!(app.session.doc().unwrap().revision, revision);
}

/// Enter on the focused Fewer Options / More Options button toggles the options; it doesn't
/// also make the table of contents.
#[test]
fn enter_on_the_toc_options_toggle_only_toggles() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    open_toc(&mut app);
    let revision = app.session.doc().unwrap().revision;
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("toc_toggle_test_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(3);
    h.get_by_label("Fewer Options").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let d = h.state().ui.dialog.as_ref().expect("the dialog stays open");
    assert_eq!((d.id.as_str(), d.b("moreOptions")), (TOC, false), "the options are fewer");
    assert_eq!(h.state().session.doc().unwrap().revision, revision, "no table of contents made");
    assert!(h.query_by_label("More Options").is_some());
}

/// The title stays readable beside the style selector after the grid settles.
#[test]
fn toc_title_field_shows_the_whole_default_title() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    open_toc(&mut app);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    let title_row = |labels: &[(String, egui::Rect, egui::Rect)]| {
        let y = visible_label(labels, screen, "Title:").center().y;
        labels.iter().filter(|(_, rect, _)| (rect.center().y - y).abs() < 2.0).cloned().collect::<Vec<_>>()
    };
    visible_label(&title_row(&labels), screen, "Contents");
    app.ui.dialog.as_mut().unwrap().fields.insert("title".into(), json!("Table of Contents"));
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&title_row(&labels), screen, "Table of Contents");
    // A small window: the title narrows and the style selector beside it stays in view.
    let small = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(450.0, 280.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, small, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, small, vec![]);
    let y = visible_label(&labels, small, "Title:").center().y;
    let row: Vec<_> = labels.iter().filter(|(_, rect, _)| (rect.center().y - y).abs() < 2.0).cloned().collect();
    let style = visible_label(&row, small, "TOC Title");
    // The selector is 200 pt wide from just before its text: all of it is in the dialog body.
    let (_, _, body) = row.iter().find(|(text, _, _)| text == "Style:").unwrap();
    assert!(style.min.x - 4.0 + 200.0 <= body.max.x, "the style selector fits the dialog: {style:?} in {body:?}");
}

/// The bookmarks checkbox persists through generation and reopening the dialog.
#[test]
fn toc_bookmarks_checkbox_sets_and_reopens_the_persisted_option() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    open_toc(&mut app);
    assert!(app.ui.dialog.as_ref().unwrap().b("createBookmarks"));
    app.ui.dialog.as_mut().unwrap().fields.insert("included".into(), json!([{"style": "Headline", "level": 1}]));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "Create PDF Bookmarks");
    confirm(&mut app).unwrap();
    assert!(app.session.doc().unwrap().doc.toc.as_ref().unwrap().create_bookmarks);
    assert!(!app.session.doc().unwrap().doc.bookmarks.is_empty());
    open_toc(&mut app);
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "Create PDF Bookmarks").center());
    confirm(&mut app).unwrap();
    assert!(app.session.doc().unwrap().doc.bookmarks.is_empty());
    open_toc(&mut app);
    assert!(!app.ui.dialog.as_ref().unwrap().b("createBookmarks"));
}

#[test]
fn corner_options_dialog_sets_each_corner_with_preview_and_one_undo_step() {
    use designcraft_geom::corners::CornerShape;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [72, 72, 360, 360]})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    let corners = |app: &DesignApp| app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().corners.corners;
    let undo = |app: &DesignApp| app.session.doc().unwrap().history.undo.len();
    let set = |app: &mut DesignApp, k: &str, v: Value| {
        app.ui.dialog.as_mut().unwrap().fields.insert(k.into(), v);
    };
    let u0 = undo(&app);
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    // Object › Corner Options… opens InDesign's dialog, not a form of the command's params.
    crate::menus::activate(&mut app, "object.cornerOptions", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(CORNER_OPTIONS));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    for expected in ["Corner Options", "Corner Size and Shape:", "Preview", "OK", "Cancel"] {
        visible_label(&labels, screen, expected);
    }
    assert!(!labels.iter().any(|(t, _, _)| t.trim() == "Ids"), "no raw command fields");
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("size1"), d.s("shape1"), d.b("link")), ("0p0".into(), "none".into(), true), "seeded from the frame, linked");
    // Linked: a corner changed is all four.
    set(&mut app, "size0", json!("1p0"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("size2"), "1p0");
    // Unlinked, only the top-right corner rounds, as in the tutorial.
    set(&mut app, "link", json!(false));
    for k in 0..4 {
        set(&mut app, &format!("size{k}"), json!("0"));
    }
    set(&mut app, "size1", json!("3 cm"));
    set(&mut app, "shape1", json!("rounded"));
    set(&mut app, "preview", json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(corners(&app)[1].shape, CornerShape::Rounded, "Preview shows it");
    assert_eq!(undo(&app), u0, "without an undo step");
    set(&mut app, "preview", json!(false));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    assert_eq!(corners(&app)[1].shape, CornerShape::None, "Preview off puts it back");
    set(&mut app, "preview", json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    confirm(&mut app).unwrap();
    let c = corners(&app);
    assert_eq!(c.map(|c| c.shape), [CornerShape::None, CornerShape::Rounded, CornerShape::None, CornerShape::None]);
    assert!((c[1].size - 3.0 / 2.54 * 72.0).abs() < 1e-6, "{}", c[1].size);
    assert_eq!(undo(&app), u0 + 1, "one undo step");
    // Reopened, it shows the frame's corners, no longer linked.
    crate::menus::activate(&mut app, "object.cornerOptions", &Value::Null);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("shape1"), d.s("shape0"), d.b("link")), ("rounded".into(), "none".into(), false));
    // A size that does not parse keeps the dialog open with the error; so does a shape the
    // dialog doesn't offer (rather than another shape taking its place).
    set(&mut app, "size0", json!("abc"));
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_some());
    set(&mut app, "size0", json!("0"));
    set(&mut app, "shape0", json!("spiky"));
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_some());
    cancel(&mut app);
    assert_eq!(corners(&app), c);
}

/// Several objects: the dialog shows the first one's corners, and OK sets only the corners
/// edited; the others keep each object's own. A linked edit sets all four.
#[test]
fn corner_options_keep_each_objects_untouched_corners() {
    use designcraft_geom::corners::CornerShape;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let a = app.run("frame.create", json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b = app.run("frame.create", json!({"rect": [272, 72, 400, 200]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.cornerOptions", json!({"ids": [b], "shape": "bevel", "size": 12})).unwrap();
    app.run("selection.set", json!({"ids": [a, b]})).unwrap();
    let corners = |app: &DesignApp, id: u64| app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().corners.corners;
    let set = |app: &mut DesignApp, k: &str, v: Value| {
        app.ui.dialog.as_mut().unwrap().fields.insert(k.into(), v);
    };
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let b0 = corners(&app, b);
    // Unlinked: only the top-right corner rounds, on both.
    crate::menus::activate(&mut app, "object.cornerOptions", &Value::Null);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    set(&mut app, "link", json!(false));
    set(&mut app, "size1", json!("1p0"));
    set(&mut app, "shape1", json!("rounded"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    confirm(&mut app).unwrap();
    let (ca, cb) = (corners(&app, a), corners(&app, b));
    assert_eq!(ca.map(|c| c.shape), [CornerShape::None, CornerShape::Rounded, CornerShape::None, CornerShape::None]);
    assert_eq!(cb.map(|c| c.shape), [CornerShape::Bevel, CornerShape::Rounded, CornerShape::Bevel, CornerShape::Bevel], "b keeps its others");
    assert_eq!((cb[0], cb[2], cb[3]), (b0[0], b0[2], b0[3]));
    assert_eq!(ca[1], cb[1]);
    // Linked: a corner set to the first object's own value still sets all four, on both.
    crate::menus::activate(&mut app, "object.cornerOptions", &Value::Null);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    set(&mut app, "link", json!(true));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    set(&mut app, "size0", json!("0p6"));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    confirm(&mut app).unwrap();
    let (ca, cb) = (corners(&app, a), corners(&app, b));
    assert_eq!(ca, cb, "all four, on both");
    assert!(ca.iter().all(|c| c.shape == CornerShape::None && (c.size - 6.0).abs() < 1e-6), "{ca:?}");
}

#[test]
fn on_a_page_without_a_section_the_window_is_new_section() {
    // Chris Nielsen's "Numbering Page Sections" (4:43): page 3 selected, the Pages panel menu's
    // Numbering & Section Options opens New Section with Start Section on and 1 offered.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 6, "facingPages": true})).unwrap();
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0)));
    crate::canvas::go_to_page(&mut app, 2);
    crate::menus::activate(&mut app, "layout.section", &Value::Null);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(
        (d.n("page"), d.b("newSection"), d.b("startSection"), d.b("automatic"), d.s("startNumber")),
        (Some(3.0), true, true, true, "1".into())
    );
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1178.0, 814.0));
    for _ in 0..3 {
        dialog_frame(&mut app, &ctx, screen, vec![]);
    }
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    visible_label(&labels, screen, "New Section");
    // Typing a number in the field chooses Start Page Numbering at; OK: page 3 is page 5 (odd,
    // so a facing page stays on the right).
    let field = visible_label(&labels, screen, "1");
    click_dialog(&mut app, &ctx, screen, field.center());
    dialog_frame(
        &mut app,
        &ctx,
        screen,
        vec![
            egui::Event::Key { key: egui::Key::End, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
            egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
            egui::Event::Text("5".into()),
        ],
    );
    assert!(!app.ui.dialog.as_ref().unwrap().b("automatic"), "typing chose Start Page Numbering at");
    let labels = dialog_frame(&mut app, &ctx, screen, vec![]);
    click_dialog(&mut app, &ctx, screen, visible_label(&labels, screen, "OK").center());
    assert!(app.ui.dialog.is_none());
    assert_eq!(app.session.active().unwrap().doc.page_name(2), "5");
    // Opened again on that page, it is Numbering & Section Options, showing the section.
    crate::menus::activate(&mut app, "layout.section", &Value::Null);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.b("newSection"), d.b("startSection"), d.b("automatic"), d.s("startNumber")), (false, true, false, "5".into()));
    let labels = (0..4).map(|_| dialog_frame(&mut app, &ctx, screen, vec![])).last().unwrap();
    visible_label(&labels, screen, "Numbering & Section Options");
    assert!(!labels.iter().any(|(t, _, _)| t == "New Section"));
}

/// Find/Change's Change and Change/Find, as InDesign's: Find Next selects a match, Change/Find
/// changes it and selects the next, Change changes that one and keeps it selected. With no
/// text selected they're off.
#[test]
fn change_and_change_find_change_the_found_text() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "red red | red"})).unwrap();
    let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
    app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    app.run("app.findChange", json!({})).unwrap();
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("find".into(), json!("red"));
        d.fields.insert("change".into(), json!("blue"));
    }
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let key = egui::Id::unique("change_find_test_fonts");
            if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                crate::theme::install_fonts(ui.ctx(), "");
                ui.data_mut(|d| d.insert_temp(key, true));
                return;
            }
            show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    assert!(h.query_by_value("Document").is_some(), "the Search choices are InDesign's");
    assert!(h.get_by_label("Change").accesskit_node().is_disabled(), "nothing found yet");
    let text = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.story(sid).unwrap().text.clone();
    let selected = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().selection.text.unwrap().range();
    h.get_by_label("Find Next").click();
    h.run_steps(3);
    assert_eq!(selected(&h), 0..3);
    h.get_by_label("Change/Find").click();
    h.run_steps(3);
    assert_eq!((text(&h), selected(&h)), ("blue red | red".to_string(), 5..8));
    h.get_by_label("Change").click();
    h.run_steps(3);
    assert_eq!((text(&h), selected(&h)), ("blue blue | red".to_string(), 5..9));
    assert_eq!(h.state().ui.dialog.as_ref().unwrap().fields["status"], json!("1 replacement(s) made"));
}

/// Insert Table: the dimensions as typed, and the Table Style chosen is applied to the new
/// table; [Basic Table] (the default) leaves it unstyled.
#[test]
fn insert_table_applies_its_dimensions_and_table_style() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.table.create", json!({"name": "Grid"})).unwrap();
    for (style, expected) in [("Grid", "Grid"), (designcraft_doc::BASIC_TABLE, "")] {
        app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text"})).unwrap();
        assert_eq!(app.run("app.insertTableDialog", json!({})).unwrap(), Value::Null);
        for (field, value) in [("bodyRows", json!(5)), ("columns", json!(3)), ("headerRows", json!(1)), ("tableStyle", json!(style))] {
            ctl(&mut app, "ui.dialog.set", json!({"field": field, "value": value}));
        }
        assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
        let t = app.run("table.get", json!({})).unwrap();
        let len = |k: &str| t[k].as_array().map_or(0, Vec::len);
        assert_eq!((len("rows"), len("columns"), t["headerRows"].as_u64()), (6, 3, Some(1)), "{t}");
        assert_eq!(t["style"].as_str().unwrap_or(""), expected, "{t}");
        // One Insert Table, one undo.
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.run("table.get", json!({})).is_err(), "the table is gone");
    }
    // A null style is no style: the table is made, unstyled.
    app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text"})).unwrap();
    app.run("app.insertTableDialog", json!({})).unwrap();
    ctl(&mut app, "ui.dialog.set", json!({"field": "tableStyle", "value": null}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    assert_eq!(app.run("table.get", json!({})).unwrap()["style"].as_str().unwrap_or(""), "");
    app.run("edit.undo", json!({})).unwrap();
    // A style that no longer exists changes nothing.
    let tables = |app: &DesignApp| app.session.active().unwrap().doc.stories.values().map(|s| s.tables.len()).sum::<usize>();
    app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text"})).unwrap();
    app.run("app.insertTableDialog", json!({})).unwrap();
    ctl(&mut app, "ui.dialog.set", json!({"field": "tableStyle", "value": "Gone"}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], false);
    assert_eq!(tables(&app), 0);
    let d = app.ui.dialog.as_ref().expect("the dialog stays open to be corrected");
    assert_eq!((d.id.as_str(), d.s("tableStyle")), ("insertTable", "Gone".to_string()));
    // So does a style that isn't a name: the command refuses it, rather than making the table
    // unstyled.
    ctl(&mut app, "ui.dialog.set", json!({"field": "tableStyle", "value": 42}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], false);
    assert_eq!(tables(&app), 0);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("insertTable"), "the dialog stays open");
}

/// Convert Text to Table: available with text selected (not with a caret alone); its
/// separators and Number of Columns shape the table. Convert Table to Text takes it back with
/// the separators chosen there.
#[test]
fn convert_dialogs_use_their_separators() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let text = "Name:\nAddress:\nCity:\nState:";
    let sid = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": text})).unwrap()["story"].clone();
    app.run("text.select", json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    assert!(!crate::menus::menu_enabled(&app, "app.convertTextToTableDialog"), "a caret alone");
    assert!(!crate::menus::menu_enabled(&app, "app.convertTableToTextDialog"), "no table");
    app.run("text.select", json!({"story": sid, "anchor": 0, "focus": text.len()})).unwrap();
    assert!(crate::menus::menu_enabled(&app, "app.convertTextToTableDialog"));
    app.run("app.convertTextToTableDialog", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("convertTextToTable"));
    // "comma" and a typed "," are the same separator, so Number of Columns applies; a count of
    // 0 is refused, not taken as 1, and the dialog stays open.
    ctl(&mut app, "ui.dialog.set", json!({"field": "columnSeparator", "value": "comma"}));
    ctl(&mut app, "ui.dialog.set", json!({"field": "rowSeparator", "value": ","}));
    assert!(same_separators(app.ui.dialog.as_ref().unwrap()));
    ctl(&mut app, "ui.dialog.set", json!({"field": "columns", "value": 0}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], false);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("convertTextToTable"));
    // An emptied separator: the command refuses it and the dialog stays open, as typed.
    ctl(&mut app, "ui.dialog.set", json!({"field": "rowSeparator", "value": ""}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], false);
    assert_eq!(app.ui.dialog.as_ref().map(|d| (d.id.as_str(), d.s("rowSeparator"))), Some(("convertTextToTable", String::new())));
    for (field, value) in [("columnSeparator", json!("paragraph")), ("rowSeparator", json!("paragraph")), ("columns", json!(2))] {
        ctl(&mut app, "ui.dialog.set", json!({"field": field, "value": value}));
    }
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    let t = app.run("table.get", json!({})).unwrap();
    let len = |k: &str| t[k].as_array().map_or(0, Vec::len);
    assert_eq!((len("rows"), len("columns")), (2, 2), "{t}");
    assert!(crate::menus::menu_enabled(&app, "app.convertTableToTextDialog"));
    app.run("app.convertTableToTextDialog", json!({})).unwrap();
    ctl(&mut app, "ui.dialog.set", json!({"field": "columnSeparator", "value": ", "}));
    assert_eq!(ctl(&mut app, "ui.dialog.confirm", json!({}))["ok"], true);
    let story = app.session.active().unwrap().doc.story(designcraft_doc::StoryId(sid.as_u64().unwrap())).unwrap().text.clone();
    // (The empty paragraph after a table that ends its story stays after the text.)
    assert_eq!(story.trim_end(), "Name:, Address:\nCity:, State:");
}

/// The Rectangle dialog a frame-tool click opens shows the width in the horizontal ruler unit and
/// the height in the vertical one, not always picas, and reads bare numbers the same way (#1964).
#[test]
fn frame_size_dialog_follows_the_ruler_units() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "inches", "verticalUnits": "millimeters"})).unwrap();
    // As the frame tool asks: a click at (36, 36), 72 pt by 72 pt.
    app.session.ui_requests.push(designcraft_engine::UiRequest::Dialog {
        id: "frameSize".into(),
        params: json!({"spread": 0, "shape": "rectangle", "content": "graphic", "x": 36.0, "y": 36.0, "width": 72.0, "height": 72.0}),
    });
    app.after_engine();
    let d = app.ui.dialog.as_ref().expect("the Rectangle dialog");
    assert_eq!((d.id.as_str(), d.unit), ("frameSize", Unit::Inches));
    assert_eq!(d.s("width"), format_measure(72.0, Unit::Inches));
    assert_eq!(d.s("height"), format_measure(72.0, Unit::Millimeters));
    assert!(!d.s("width").contains('p') && !d.s("height").contains('p'), "no picas: {} x {}", d.s("width"), d.s("height"));
    // Bare numbers typed in each field are in that field's unit: 2 in by 50 mm.
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("width".into(), json!("2"));
    d.fields.insert("height".into(), json!("50"));
    let before = app.session.doc().unwrap().doc.clone();
    confirm(&mut app).unwrap();
    let after = &app.session.doc().unwrap().doc;
    let added: Vec<_> = after.spreads[0].items.iter().filter(|i| !before.spreads[0].items.iter().any(|b| b.id == i.id)).collect();
    assert_eq!(added.len(), 1, "one frame");
    let b = added[0].bounds();
    assert!((b.width() - 144.0).abs() < 0.01 && (b.height() - 50.0 / 25.4 * 72.0).abs() < 0.01, "{b:?}");
    // The properties panel's link opens it in the same units.
    let d = frame_size_dialog(&app, json!({"width": 36.0, "height": 36.0}));
    assert_eq!((d.s("width"), d.s("height")), (format_measure(36.0, Unit::Inches), format_measure(36.0, Unit::Millimeters)));
    // Every ruler unit: the shown size reads back as the size, so OK leaves a 72 pt frame 72 pt.
    let units = serde_json::to_value(Unit::ALL).unwrap();
    for (unit, name) in Unit::ALL.iter().zip(units.as_array().unwrap()) {
        app.run("document.preferences", json!({"horizontalUnits": name, "verticalUnits": name})).unwrap();
        let d = frame_size_dialog(&app, json!({"width": 72.0, "height": 145.0}));
        assert_eq!(d.unit, *unit);
        for (k, pt) in [("width", 72.0), ("height", 145.0)] {
            let back = d.m_in(k, *unit).unwrap_or(f64::NAN);
            assert!((back - pt).abs() < 0.05, "{name}: {k} shows {:?}, reads back {back}", d.s(k));
        }
    }
}

/// #2055 review: the Rectangle dialog reads the height in the vertical unit it showed when it
/// opened. Rulers switched while it is open (the control channel) leave a typed 50 at 50 mm.
#[test]
fn frame_size_dialog_keeps_its_units_while_open() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "millimeters", "verticalUnits": "millimeters"})).unwrap();
    app.session.ui_requests.push(designcraft_engine::UiRequest::Dialog {
        id: "frameSize".into(),
        params: json!({"spread": 0, "shape": "rectangle", "content": "graphic", "x": 36.0, "y": 36.0, "width": 72.0, "height": 72.0}),
    });
    app.after_engine();
    let d = app.ui.dialog.as_mut().expect("the Rectangle dialog");
    d.fields.insert("width".into(), json!("50"));
    d.fields.insert("height".into(), json!("50"));
    app.run("document.preferences", json!({"horizontalUnits": "inches", "verticalUnits": "inches"})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    confirm(&mut app).unwrap();
    let after = &app.session.doc().unwrap().doc;
    let added: Vec<_> = after.spreads[0].items.iter().filter(|i| !before.spreads[0].items.iter().any(|b| b.id == i.id)).collect();
    assert_eq!(added.len(), 1, "one frame");
    let b = added[0].bounds();
    let mm50 = 50.0 / 25.4 * 72.0;
    assert!((b.width() - mm50).abs() < 0.01 && (b.height() - mm50).abs() < 0.01, "50 mm by 50 mm (about 141.73 pt): {b:?}");
    // A dialog made without the vertical unit (`Dialog::new`) reads the height in its own unit.
    let mut d = Dialog::new("frameSize", json!({"width": "2", "height": "3"}));
    d.unit = Unit::Inches;
    assert_eq!(d.vertical_unit, None);
    app.ui.dialog = Some(d);
    let before = app.session.doc().unwrap().doc.clone();
    confirm(&mut app).unwrap();
    let after = &app.session.doc().unwrap().doc;
    let added: Vec<_> = after.spreads[0].items.iter().filter(|i| !before.spreads[0].items.iter().any(|b| b.id == i.id)).collect();
    assert_eq!(added.len(), 1, "one frame");
    let b = added[0].bounds();
    assert!((b.width() - 144.0).abs() < 0.01 && (b.height() - 216.0).abs() < 0.01, "{b:?}");
}

#[test]
fn parent_resize_exact_dialog_keeps_its_target_and_rejects_invalid_input() {
    use designcraft_tools::{PointerEvent, PointerKind};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":400,"height":600,"pages":3,"facingPages":true})).unwrap();
    app.run("layout.parents.new", json!({"prefix":"B"})).unwrap();
    app.run("layout.parents.edit", json!({"on":true})).unwrap();
    app.session.set_tool("page");
    let before = app.session.doc().unwrap().doc.clone();
    let sr = designcraft_doc::SpreadRef::Parent(1);
    let p = app.session.layout().spread_page_rect(&before, sr, 1).unwrap().center();
    app.session.pointer(&PointerEvent::new(PointerKind::DoubleClick, p.x, p.y), designcraft_engine::ViewInfo::at_zoom(1.0)).unwrap();
    let request = app.session.ui_requests.pop().unwrap();
    let designcraft_engine::UiRequest::Dialog { id, params } = request else { panic!("expected exact-size dialog") };
    app.ui.dialog = Some(Dialog::new(&id, params));
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("width".into(), json!("530"));
    d.fields.insert("height".into(), json!("710"));
    confirm(&mut app).unwrap();
    let doc = &app.session.doc().unwrap().doc;
    assert_eq!((doc.parents[1].pages[1].width, doc.parents[1].pages[1].height), (530.0, 710.0));
    assert_eq!(doc.parents[0], before.parents[0]);
    assert_eq!(doc.spreads, before.spreads);
    let saved = doc.clone();
    app.ui.dialog = Some(Dialog::new("cmd:layout.parentPageSize", json!({"parent":saved.parents[1].id.0,"page":1,"width":"NaN"})));
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_some());
    assert!(std::sync::Arc::ptr_eq(&saved, &app.session.doc().unwrap().doc));
}

/// #2397: opening Text Frame Options focuses the Columns count field, so Ctrl/Cmd+B, Up, Up,
/// Return changes 1 column to 3 without the mouse.
#[test]
fn text_frame_options_opens_with_the_columns_field_focused() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "content": "text", "text": "Hello"})).unwrap();
    let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    crate::menus::activate(&mut app, "object.textFrameOptions", &Value::Null);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("textFrameOptions"));
    let ctx = dialog_context("en");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    dialog_frame(&mut app, &ctx, screen, vec![]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let up = || egui::Event::Key { key: egui::Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    dialog_frame(&mut app, &ctx, screen, vec![up()]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    dialog_frame(&mut app, &ctx, screen, vec![up()]);
    dialog_frame(&mut app, &ctx, screen, vec![]);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.n("columns"), Some(3.0), "two Up presses step 1 column to 3: {:?}", d.fields.get("columns"));
    confirm(&mut app).unwrap();
    assert_eq!(app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.columns, 3);
}
