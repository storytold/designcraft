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

/// `count` frames, each through the app's input hook: the framework's runtime needs the pass's input (and the runtime
/// installed on the context) before a dialog's controls take a press, as `table_layout_kit::steps` does for the other
/// dialog tests.
fn binding_steps(h: &mut egui_kittest::Harness<'_, DesignApp>, count: usize) {
    for _ in 0..count {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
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
    let ctx = egui::Context::default();
    // The framework's modal takes a press on its body only with its runtime installed on the context and the pass's
    // input fed to it; without them the modal's cover layer answers every press in the dialog.
    app.install_framework(&ctx);
    app.raw_input_hook(&ctx, &mut egui::RawInput::default());
    let mut h = Harness::builder()
        .with_context(ctx)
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
    binding_steps(&mut h, 3);
    assert!(h.query_by_label("Binding:").is_none(), "the whole binding field is hidden while the preference is off");
    assert!(h.query_by_label("Right to Left").is_none(), "hidden while the preference is off");
    h.state_mut().run("prefs.set", json!({"rtlFeatures": true})).unwrap();
    binding_steps(&mut h, 3);
    assert_eq!(h.get_by_label("Left to Right").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_label("Right to Left").click();
    binding_steps(&mut h, 3);
    h.get_by_label("OK").click();
    binding_steps(&mut h, 3);
    assert!(h.state().session.active().unwrap().doc.settings.right_to_left_binding);
    // With the preference off in an English interface, a right-to-left bound document still shows it.
    h.state_mut().run("prefs.set", json!({"rtlFeatures": false})).unwrap();
    crate::menus::activate(h.state_mut(), "layout.documentSetup", &Value::Null);
    h.run_steps(3);
    assert_eq!(h.get_by_label("Right to Left").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
}

#[test]
fn document_setup_keeps_resized_pages_unless_the_size_is_edited() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3})).unwrap();
    app.run("layout.pageSize", json!({"pages": [2], "width": 300, "height": 400})).unwrap();
    let parent = app.session.active().unwrap().doc.parents[0].id.0;
    app.run("layout.parentPageSize", json!({"parent": parent, "page": 0, "width": 320, "height": 420})).unwrap();
    let sizes = |app: &DesignApp| {
        let doc = &app.session.active().unwrap().doc;
        doc.spreads.iter().chain(&doc.parents).flat_map(|s| &s.pages).map(|p| (p.width, p.height)).collect::<Vec<_>>()
    };
    let before = sizes(&app);
    assert_eq!(before[1], (300.0, 400.0));
    assert_eq!(before[3], (320.0, 420.0));
    // Bleed only, then margins only: no page changes size.
    for edit in [json!({"bleedTop": "9 pt", "bleedBottom": "9 pt", "bleedInside": "9 pt", "bleedOutside": "9 pt"}), json!({"marginTop": "1p0"})] {
        crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
        setup_fields(&mut app, edit.clone());
        confirm(&mut app).unwrap();
        assert_eq!(sizes(&app), before, "{edit}");
    }
    // Edit the height while page 2 still has its own width.
    assert_ne!(before[0].0, before[1].0);
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    setup_fields(&mut app, json!({"height": "600 pt"}));
    confirm(&mut app).unwrap();
    let expected: Vec<_> = before.iter().map(|&(width, _)| (width, 600.0)).collect();
    assert_eq!(sizes(&app), expected);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(sizes(&app), before);
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(sizes(&app), expected);
    app.run("edit.undo", json!({})).unwrap();

    // A width-only edit starts with the original, different heights.
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    setup_fields(&mut app, json!({"width": "500 pt"}));
    confirm(&mut app).unwrap();
    let expected: Vec<_> = before.iter().map(|&(_, height)| (500.0, height)).collect();
    assert_eq!(sizes(&app), expected);

    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    setup_fields(&mut app, json!({"width": "520 pt", "height": "620 pt"}));
    confirm(&mut app).unwrap();
    assert_eq!(sizes(&app), vec![(520.0, 620.0); before.len()]);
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
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
    assert_eq!(diagonal_lines_of(&app, 0, a), [Crossed, No, No, No]);
    // Another document with a table selection becomes active: OK is refused and changes neither
    // document, and the dialog stays open.
    app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    let b = table_document_for_diagonals(&mut app);
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("topRight");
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
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
    app.run("table.insertRowAbove", json!({})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none(), "a dialog whose table changed closes");
    // The new row takes the formatting of the row below it.
    assert_eq!(diagonal_lines_of(&app, 0, a), [TopRight, No, TopRight, No, No, No]);
    // The first document is closed while the dialog is open: OK is refused and the dialog closes.
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
    app.run("file.close", json!({"index": 0})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none(), "a dialog whose document was closed closes");
    assert_eq!(diagonal_lines_of(&app, 0, b), [No; 4]);
}

#[test]
fn diagonal_lines_dialog_is_refused_when_rows_sort_under_equal_text() {
    use designcraft_doc::DiagonalLines::{Crossed, None as No};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let tid = table_document_for_diagonals(&mut app);
    for (r, (a, b)) in [("same", "B"), ("same", "A")].into_iter().enumerate() {
        app.run("table.setCell", json!({"rows": [r, r], "cols": [0, 0], "text": a})).unwrap();
        app.run("table.setCell", json!({"rows": [r, r], "cols": [1, 1], "text": b})).unwrap();
    }
    // The sort moves the target row down; the cell that takes its place has the same text, and OK
    // still refuses.
    app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
    app.run("table.sortRows", json!({"rows": [0, 1], "cols": [0, 1], "column": 1})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert_eq!(diagonal_lines_of(&app, 0, tid), [No; 4]);
    // An edit outside the table leaves the target cell where it was: OK applies.
    app.ui.dialog = None;
    app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
    app.run("frame.create", json!({"rect": [420, 72, 500, 140], "content": "text", "text": "elsewhere"})).unwrap();
    confirm(&mut app).unwrap();
    assert_eq!(diagonal_lines_of(&app, 0, tid), [Crossed, No, No, No]);
}

#[test]
fn diagonal_lines_dialog_is_refused_when_new_contents_reuse_the_old_address() {
    use designcraft_doc::DiagonalLines::None as No;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let tid = table_document_for_diagonals(&mut app);
    app.run("app.diagonalLinesDialog", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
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
    assert_eq!(d.fields["seed"]["diagonal"]["type"], json!({"kind": "solid"}));
    // The Type list picks a stroke type by name.
    d.fields["diagonal"]["type"] = json!("solid");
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
    app.ui.dialog.as_mut().unwrap().fields["diagonal"]["lines"] = json!("crossed");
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
    let ctx = crate::test_window::context();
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
    let ctx = crate::test_window::context();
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
    let ctx = crate::test_window::context();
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
        json!({"p.keepWithNext": 2, "p.keepWithPrevious": true, "p.keepLinesTogether": true, "p.keepAllLines": false, "p.keepFirst": 3,
            "p.startParagraph": "nextPage", "p.borderOn": true, "p.borderWeights": [2.0, 0.0, 2.0, 0.0]}),
    );
    assert_eq!(para["keepWithNext"], 2);
    assert_eq!(para["keepWithPrevious"], true);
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
fn paragraph_style_options_keep_a_bad_grep_pattern_open_with_the_error() {
    let (mut app, _) = ruled_paragraph();
    let ctx = crate::test_window::context();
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
    let ctx = crate::test_window::context();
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

#[test]
fn justification_dialog_applies_to_a_local_paragraph_and_cancel_changes_nothing() {
    let (mut app, story) = two_paragraphs();
    let ctx = crate::test_window::context();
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

    // Cancel (Escape) leaves the paragraph alone. The shipping window runs the framework's forms on the installed runtime,
    // which takes the Escape for the dialog; the runtime strips it from egui's input for the legacy form.
    app.install_framework(&ctx);
    let installed = |app: &mut DesignApp, events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        app.raw_input_hook(&ctx, &mut input);
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    app.run("app.justificationDialog", json!({})).unwrap();
    for _ in 0..3 {
        installed(&mut app, vec![]);
    }
    app.ui.dialog.as_mut().unwrap().fields.insert("wordSpaceDesired".into(), json!(1.2));
    installed(&mut app, vec![]);
    let before = undo_steps(&app);
    let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    installed(&mut app, vec![escape]);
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
    let ctx = crate::test_window::context();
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

/// Paragraph Style Options › Justification sets Auto Leading and Single Word Justification on the
/// style, and refuses an Auto Leading out of range.
#[test]
fn paragraph_style_options_justification_sets_auto_leading_and_single_word_justification() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Headline"})).unwrap();
    let ctx = crate::test_window::context();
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
/// refused, since the reverted document is another document. A frame made after the Revert gets
/// an id of its own.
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
    assert_ne!(a["id"], b["id"], "the reverted document doesn't give a new frame the unsaved frame's id");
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
    let before = app.session.active().unwrap().doc.tocs[0].clone();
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
    assert_eq!(st.doc.tocs[0].entries, before.entries);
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

/// The reason OK is refused shows in every Character Style Options section, not only General.
#[test]
fn character_style_options_show_why_ok_waits_in_every_section() {
    use super::table_layout_kit as kit;
    use egui_kittest::kittest::Queryable;
    for section in ["general", "advanced", "openType"] {
        let mut app = kit::app(1, false);
        let name = app.session.execute("style.character.create", &json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
        app.ui.dialog = Some(Dialog::new("characterStyleOptions", json!({"name": name, "section": section, "c.tracking": 20.0})));
        app.session.begin_interaction("Move").unwrap();
        assert_eq!(confirm(&mut app).unwrap_err(), FINISH_OPEN_INTERACTION, "{section}");
        let mut h = kit::harness_sized(app, egui::vec2(1400.0, 900.0));
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).s("section"), section);
        assert!(h.query_by_label(FINISH_OPEN_INTERACTION).is_some(), "{section}: the reason shows");
        h.state_mut().session.cancel_interaction();
        cancel(h.state_mut());
    }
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
        "colorAbove",
        "colorCompression",
        "colorConversion",
        "colorDownsample",
        "colorPpi",
        "colorQuality",
        "destination",
        "flatten",
        "grayAbove",
        "grayCompression",
        "grayDownsample",
        "grayPpi",
        "grayQuality",
        "marksBleed",
        "marksColorBars",
        "marksCrop",
        "marksOffset",
        "marksPageInfo",
        "marksRegistration",
        "marksType",
        "marksWeight",
        "monoAbove",
        "monoDownsample",
        "monoPpi",
        "preset",
        "slug",
        "spreads",
        "standard",
        "tagged",
    ];
    assert_eq!(keys, expected);
    assert_eq!(d.fields["preset"].as_str(), Some("Desktop Printing"));
    assert_eq!(d.fields["standard"].as_str(), Some("none"));
    // The defaults are the Desktop Printing preset's.
    let mut preset = d.clone();
    apply_pdf_preset(&mut preset, "Desktop Printing");
    assert_eq!(preset.fields, d.fields);
    assert_eq!(d.fields["colorPpi"].as_str(), Some("300"));
    assert_eq!(d.fields["monoAbove"].as_str(), Some("1800"));
    assert_eq!(d.fields["flatten"].as_str(), Some(""));
    assert_eq!(d.fields["spreads"].as_bool(), Some(false));
    assert_eq!(d.fields["bleed"].as_bool(), Some(true));
    assert_eq!(d.fields["marksCrop"].as_bool(), Some(false));
    assert_eq!(d.fields["marksBleed"].as_bool(), Some(false));
    assert_eq!(d.fields["marksPageInfo"].as_bool(), Some(false));
    assert_eq!(d.fields["marksWeight"].as_str(), Some("0.25 pt"));
    assert_eq!(d.fields["marksOffset"].as_str(), Some("6 pt"));
    assert_eq!(d.fields["tagged"].as_bool(), Some(true));
}

/// Use Document Bleed Settings sends `bleed: true`; off, the four amounts (a bare number in the document's units) go as
/// points, and one the command can't take is sent as it is, so that it is refused. Include Slug Area sends `slug`.
#[test]
fn pdf_export_own_bleed_and_slug_params() {
    let mut d = Dialog::new("pdfExport", json!({}));
    d.unit = Unit::Points;
    let p = pdf_export_params(&d);
    assert_eq!((p["bleed"].clone(), p.get("slug")), (json!(true), None));
    for (k, v) in [("bleed", json!(false)), ("slug", json!(true)), ("bleedTop", json!("9")), ("bleedBottom", json!("0p6"))] {
        d.fields.insert(k.into(), v);
    }
    let p = pdf_export_params(&d);
    assert_eq!((&p["bleed"], &p["slug"]), (&json!([9.0, 6.0, 0.0, 0.0]), &json!(true)));
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    for bad in ["x", "-3", "20in"] {
        d.fields.insert("bleedInside".into(), json!(bad));
        assert!(super::marks_bleed::check(&d).is_some(), "{bad}");
        let refused = app.session.execute("file.exportPdf", &pdf_export_params(&d)).unwrap_err().to_string();
        assert!(refused.contains("`bleed`"), "{bad}: {refused}");
    }
}

/// An own bleed starts at nothing, and once used is remembered with its unit (a document in other units shows the same
/// amount), as is an own slug; the document's bleed and slug are not, so the next document shows its own.
#[test]
fn pdf_export_own_bleed_and_slug_are_remembered_when_used() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Ok(())));
    app.session.execute("file.new", &json!({"bleed": 9, "slug": 18, "units": "points"})).unwrap();
    let export = |app: &mut crate::DesignApp, fields: &[(&str, Value)]| {
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/designcraft-own-bleed.pdf".into())));
        crate::dialogs::open_pdf_export(app);
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.extend(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
        confirm(app).unwrap();
        app.settle_dialogs();
    };
    export(&mut app, &[("slug", json!(true))]);
    let kept = &app.ui.pdf_export;
    assert!(kept.bleed && kept.slug && kept.bleed_top.is_empty() && kept.slug_top.is_empty(), "the document's are not remembered as own ones");

    export(&mut app, &[("bleed", json!(false)), ("bleedTop", json!("4")), ("slugTop", json!("30")), ("marksRegistration", json!(true))]);
    let own = |app: &mut crate::DesignApp| {
        crate::dialogs::open_pdf_export(app);
        let p = pdf_export_params(app.ui.dialog.as_ref().unwrap());
        cancel(app);
        p
    };
    let first = own(&mut app);
    assert_eq!((&first["bleed"], &first["slug"]), (&json!([4.0, 0.0, 0.0, 0.0]), &json!([30.0, 18.0, 18.0, 18.0])));
    assert_eq!(first["marks"]["registration"], true);

    // A document in other units shows the same amount in its units, not 4 of them.
    app.session.execute("file.new", &json!({"bleed": 9, "units": "millimeters"})).unwrap();
    let there = own(&mut app);
    for key in ["bleed", "slug"] {
        for side in 0..4 {
            let (a, b) = (there[key][side].as_f64().unwrap(), first[key][side].as_f64().unwrap());
            assert!((a - b).abs() < 1e-3, "{key}: {there} {first}");
        }
    }

    // Settings saved before the own bleed, with the document's bleed off, mean no bleed, and a bare offset points.
    app.ui.pdf_export = serde_json::from_value(json!({"bleed": false, "marksOffset": "6"})).unwrap();
    let old = own(&mut app);
    assert_eq!((&old["bleed"], old["marks"]["offset"].as_f64()), (&json!(false), Some(6.0)));
}

/// The `compression` option: a class without downsampling sends `none` and no resolutions, ZIP sends no quality,
/// monochrome is always `zip`, an empty threshold is left to the command's default, and a value the command can't read
/// is sent as it is, so the export is refused.
#[test]
fn pdf_export_images_param() {
    let mut d = Dialog::new("pdfExport", json!({}));
    assert_eq!(
        pdf_export_params(&d)["compression"],
        json!({
            "color": {"downsample": "bicubic", "ppi": 300.0, "abovePpi": 450.0, "compression": "auto", "quality": "maximum"},
            "gray": {"downsample": "bicubic", "ppi": 300.0, "abovePpi": 450.0, "compression": "auto", "quality": "maximum"},
            "mono": {"downsample": "bicubic", "ppi": 1200.0, "abovePpi": 1800.0, "compression": "zip"}
        })
    );
    assert!(pdf_export_params(&d).get("compressImages").is_none(), "Compression per class replaces it");
    d.fields.insert("grayDownsample".into(), json!("none"));
    d.fields.insert("grayCompression".into(), json!("zip"));
    d.fields.insert("colorDownsample".into(), json!("average"));
    d.fields.insert("colorCompression".into(), json!("jpeg"));
    d.fields.insert("colorQuality".into(), json!("medium"));
    d.fields.insert("colorAbove".into(), json!(""));
    d.fields.insert("monoDownsample".into(), json!("subsample"));
    assert_eq!(
        pdf_images_param(&d),
        json!({
            "color": {"downsample": "average", "ppi": 300.0, "compression": "jpeg", "quality": "medium"},
            "gray": {"downsample": "none", "compression": "zip"},
            "mono": {"downsample": "subsample", "ppi": 1200.0, "abovePpi": 1800.0, "compression": "zip"}
        })
    );
    // The command reads every option the dialog sends.
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.exportPdf", &json!({"compression": pdf_images_param(&d)})).unwrap();
    // A quality that is not a menu key is refused, not exported as ZIP.
    d.fields.insert("colorQuality".into(), json!("High"));
    let e = s.execute("file.exportPdf", &json!({"compression": pdf_images_param(&d)})).unwrap_err().to_string();
    assert!(e.contains("compression.color.quality"), "{e}");
}

/// A draft opened with the legacy `compressImages` and no Compression fields exports colour and grey as JPEG, as the
/// flag did; Compression fields given with it stay as given.
#[test]
fn pdf_export_draft_with_legacy_compress_images_exports_jpeg() {
    let d = Dialog::new("pdfExport", json!({"compressImages": true}));
    let compression = &pdf_export_params(&d)["compression"];
    for class in ["color", "gray"] {
        assert_eq!((&compression[class]["compression"], &compression[class]["quality"]), (&json!("jpeg"), &json!("high")), "{class}");
    }
    let d = Dialog::new("pdfExport", json!({"compressImages": true, "colorCompression": "zip"}));
    let compression = &pdf_export_params(&d)["compression"];
    assert_eq!(compression["color"]["compression"], "zip");
    assert_ne!(compression["gray"]["compression"], "jpeg");
}

/// A class that downsamples without a resolution that reads keeps the dialog open with the
/// reason, instead of exporting without downsampling; off, its resolutions don't matter.
#[test]
fn pdf_export_unreadable_resolution_keeps_the_dialog_open() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({})).unwrap();
    open_pdf_export(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("grayPpi".into(), json!("x"));
    let e = confirm(&mut app).unwrap_err();
    assert!(e.starts_with("Grayscale Images"), "{e}");
    let d = app.ui.dialog.as_ref().expect("still open");
    assert_eq!(d.s("status"), e);
    assert!(d.announce_status, "the refusal is announced");
    let mut d = d.clone();
    d.fields.insert("grayAbove".into(), json!("0"));
    d.fields.insert("grayDownsample".into(), json!("none"));
    assert!(pdf_images_error(&d, "").is_none(), "off, its resolutions don't count");
    d.fields.insert("grayDownsample".into(), json!("bicubic"));
    d.fields.insert("grayPpi".into(), json!("300"));
    assert!(pdf_images_error(&d, "").is_some(), "a threshold of 0 is refused");
    d.fields.insert("grayAbove".into(), json!(""));
    assert!(pdf_images_error(&d, "").is_none(), "an empty threshold is 1.5 × the resolution");
}

/// Output: no `output` option without a conversion; the destination only when one is picked.
#[test]
fn pdf_export_output_param() {
    let mut d = Dialog::new("pdfExport", json!({}));
    assert!(pdf_export_params(&d).get("output").is_none());
    d.fields.insert("colorConversion".into(), json!("preserveNumbers"));
    assert_eq!(pdf_export_params(&d)["output"], json!({"conversion": "preserveNumbers"}));
    d.fields.insert("destination".into(), json!(designcraft_color::cms::GENERIC_CMYK));
    assert_eq!(pdf_export_params(&d)["output"], json!({"conversion": "preserveNumbers", "destination": designcraft_color::cms::GENERIC_CMYK}));
    d.fields.insert("colorConversion".into(), json!("bogus"));
    assert!(pdf_export_params(&d).get("output").is_none());
    // Print presets leave a CMYK conversion as it is; Screen and Email converts to sRGB, which the
    // other presets turn off.
    d.fields.insert("colorConversion".into(), json!("destination"));
    apply_pdf_preset(&mut d, "PDF/X-4");
    assert_eq!(d.s("colorConversion"), "destination");
    apply_pdf_preset(&mut d, "Screen and Email");
    assert_eq!(pdf_export_params(&d)["output"], json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB}));
    apply_pdf_preset(&mut d, "Commercial Printing");
    assert!(pdf_export_params(&d).get("output").is_none());
}

/// A remembered destination that isn't loaded any more, or the working CMYK by name, opens as the
/// working CMYK; a loaded one stays.
#[test]
fn pdf_export_destination_falls_back_to_the_working_cmyk() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let working = designcraft_color::cms::active_settings().cmyk;
    let other = designcraft_color::cms::profiles()
        .into_iter()
        .find(|p| p.kind == designcraft_color::cms::ProfileKind::Cmyk && p.name != working)
        .map(|p| p.name);
    for (remembered, opens) in
        [("Gone CMYK".to_string(), String::new()), (working.clone(), String::new())].into_iter().chain(other.map(|o| (o.clone(), o)))
    {
        app.ui.pdf_export.destination = remembered.clone();
        open_pdf_export(&mut app);
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.s("destination"), opens, "{remembered}");
        // Only a profile that isn't loaded is reported; the working CMYK by name isn't a fallback.
        assert_eq!(d.s("status").contains(&remembered), remembered == "Gone CMYK", "{remembered}: {:?}", d.s("status"));
    }
}

/// The fallback from a destination that isn't loaded is announced when the dialog opens with a conversion that uses
/// it, and not when no conversion does.
#[test]
fn pdf_export_destination_fallback_is_announced_only_when_converting() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.pdf_export.destination = "Gone CMYK".into();
    for (conversion, announced) in [("destination", true), ("preserveNumbers", true), ("none", false)] {
        app.ui.pdf_export.color_conversion = conversion.into();
        open_pdf_export(&mut app);
        let d = app.ui.dialog.as_ref().unwrap();
        assert!(d.s("status").contains("Gone CMYK"), "{conversion}");
        assert_eq!(d.announce_status, announced, "{conversion}");
    }
}

/// A resolution or threshold the PDF writer refuses is caught before the dialog closes, for every
/// class; a blank threshold is never refused, nor are the fields of a class that doesn't downsample.
#[test]
fn pdf_export_resolution_outside_the_writers_range_is_refused() {
    let mut d = Dialog::new("pdfExport", json!({}));
    for (class, _) in PDF_IMAGE_CLASSES {
        for (k, v) in [("Downsample", "bicubic"), ("Ppi", "300"), ("Above", "")] {
            d.fields.insert(format!("{class}{k}"), json!(v));
        }
    }
    assert!(pdf_images_error(&d, "").is_none());
    for (class, caption) in PDF_IMAGE_CLASSES {
        let (ppi, above) = (format!("{class}Ppi"), format!("{class}Above"));
        d.fields.insert(ppi.clone(), json!("2401"));
        let e = pdf_images_error(&d, "").expect("a resolution past the range");
        assert!(e.starts_with(caption), "{e}");
        d.fields.insert(ppi.clone(), json!("2000"));
        assert!(pdf_images_error(&d, "").is_none(), "{class}: a blank threshold isn't checked");
        d.fields.insert(above.clone(), json!("2401"));
        assert!(pdf_images_error(&d, "").is_some(), "{class}: a threshold past the range");
        d.fields.insert(format!("{class}Downsample"), json!("none"));
        assert!(pdf_images_error(&d, "").is_none(), "{class}: off, its fields don't count");
        d.fields.insert(format!("{class}Downsample"), json!("bicubic"));
        d.fields.insert(ppi, json!("300"));
        d.fields.insert(above, json!(""));
    }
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
    assert!(d.s("colorDownsample") == "bicubic" && d.s("colorPpi") == "300" && d.s("colorAbove") == "450");
    assert_eq!((d.s("colorQuality"), d.s("grayQuality")), ("maximum".to_string(), "maximum".to_string()));
    assert!(d.s("monoPpi") == "1200" && d.s("monoAbove") == "1800" && d.s("monoQuality").is_empty());
    assert_eq!((d.s("colorCompression"), d.s("grayCompression")), ("auto".to_string(), "auto".to_string()));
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
    assert!(d.s("colorPpi") == "300" && d.s("colorQuality") == "maximum");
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
    assert!(d.s("colorPpi") == "100" && d.s("colorAbove") == "150" && d.s("colorQuality") == "low");
    assert_eq!((d.s("colorCompression"), d.s("grayCompression")), ("jpeg".to_string(), "jpeg".to_string()));
    assert!(d.s("grayPpi") == "100" && d.s("grayQuality") == "low" && d.s("monoPpi") == "300" && d.s("monoAbove") == "450");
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
    assert!(d.s("colorPpi") == "300" && d.s("colorQuality") == "maximum");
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
    assert!(d.s("colorPpi") == "300" && d.s("colorQuality") == "maximum");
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
    // Compression comes back as it was last used.
    app.ui.pdf_export.color_ppi = "200".into();
    app.ui.pdf_export.color_quality = "low".into();
    app.ui.pdf_export.mono_downsample = "none".into();
    open_pdf_export(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("colorPpi"), d.s("colorQuality")), ("200".to_string(), "low".to_string()));
    assert_eq!(d.s("monoDownsample"), "none");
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
    d.fields.insert("colorQuality".into(), json!("low"));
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

/// File › Export Images…: the dialog's options reach `file.exportJpeg` (a range of pages, one numbered file each, in the
/// colour space picked), and a resolution that is not a number is refused before anything is asked or written.
#[test]
fn export_images_dialog_writes_the_pages_asked_for() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 3, "facingPages": false, "width": 100, "height": 50})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("book.jpg").to_string_lossy().into_owned();
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(out)));

    app.run("app.exportImages", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!((d.id.as_str(), d.s("format").as_str(), d.s("pages").as_str()), ("exportImages", "jpeg", "all"));
    d.fields.insert("ppi".into(), json!("lots"));
    assert!(confirm(&mut app).is_err(), "a resolution that is not a number is refused");
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "nothing written");

    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("ppi".into(), json!("72"));
    d.fields.insert("pages".into(), json!("2-3"));
    d.fields.insert("colorSpace".into(), json!("gray"));
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert!(!dir.path().join("book-1.jpg").exists(), "page 1 was not asked for");
    for n in [2, 3] {
        let bytes = std::fs::read(dir.path().join(format!("book-{n}.jpg"))).unwrap();
        assert!(bytes.starts_with(b"\xFF\xD8"), "page {n} is a JPEG");
    }
}

/// Export PDF says a page range the engine refuses, in the engine's words and announced, before a file name is asked
/// for, and stays open (FND-OUT-S12).
#[test]
fn pdf_export_refuses_a_bad_range_before_asking_for_a_file() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 2})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(dir.path().join("p.pdf").to_string_lossy().into_owned())));
    open_pdf_export(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("pages".into(), json!("SecZ:1"));
    let e = confirm(&mut app).unwrap_err();
    assert!(e.contains("SecZ:1"), "{e}");
    let d = app.ui.dialog.as_ref().expect("the dialog stays open");
    assert_eq!(d.s("status"), e);
    assert!(d.announce_status, "the refusal is announced");
    assert_eq!(app.file_dialogs.queued(), 0, "no file name is asked for");
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "nothing written");
}

/// Export Images keeps its dialog open, with a message, for settings the export would refuse (a resolution or quality out
/// of range, a page range the document doesn't have, a number that isn't one), before a file name is asked for.
#[test]
fn export_images_dialog_refuses_bad_settings_before_asking_for_a_file() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 100, "height": 50})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(dir.path().join("p.jpg").to_string_lossy().into_owned())));
    app.run("app.exportImages", json!({})).unwrap();
    for (field, value) in
        [("ppi", "50"), ("ppi", "5000"), ("ppi", "NaN"), ("ppi", "inf"), ("quality", "0"), ("quality", "101"), ("pages", "9-12"), ("pages", "x")]
    {
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("ppi".into(), json!("72"));
        d.fields.insert("quality".into(), json!("85"));
        d.fields.insert("pages".into(), json!("all"));
        d.fields.insert(field.into(), json!(value));
        assert!(confirm(&mut app).is_err(), "{field} {value} is refused");
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert!(!d.s("status").is_empty() && d.announce_status, "{field} {value}: the dialog says why");
        assert_eq!(app.file_dialogs.queued(), 0, "no file name is asked for");
    }
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "nothing written");
}

/// The numbered files an export of several images makes are replaced only when the user agrees; the Save panel only
/// checked the name it was given.
#[test]
fn export_images_asks_before_replacing_numbered_files() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 3, "facingPages": false, "width": 100, "height": 50})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("book.jpg").to_string_lossy().into_owned();
    let other = dir.path().join("book-2.jpg");
    std::fs::write(&other, b"other content").unwrap();
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let answer = |yes: bool, asked: std::rc::Rc<std::cell::RefCell<Vec<String>>>, out: String| {
        move |request: &craft_dialogs::Request| match request {
            craft_dialogs::Request::File(_) => craft_dialogs::Answer::Saved { path: out.clone().into(), filter: None },
            craft_dialogs::Request::Message(m) => {
                asked.borrow_mut().push(m.description.clone());
                craft_dialogs::Answer::Message(if yes { craft_dialogs::MessageResult::Yes } else { craft_dialogs::MessageResult::No })
            }
        }
    };
    let export = |app: &mut crate::DesignApp| {
        app.run("app.exportImages", json!({})).unwrap();
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("ppi".into(), json!("72"));
        confirm(app).unwrap();
        app.settle_dialogs();
    };

    app.answer_dialogs(answer(false, asked.clone(), out.clone()));
    export(&mut app);
    assert_eq!(asked.borrow().len(), 1, "asked once for the one file that exists: {:?}", asked.borrow());
    assert_eq!(std::fs::read(&other).unwrap(), b"other content", "No leaves it");
    assert!(!dir.path().join("book-1.jpg").exists() && !dir.path().join("book-3.jpg").exists(), "and writes nothing");

    app.answer_dialogs(answer(true, asked.clone(), out));
    export(&mut app);
    assert_eq!(asked.borrow().len(), 2);
    assert!(std::fs::read(&other).unwrap().starts_with(b"\xFF\xD8"), "Yes replaces it");
    assert!(dir.path().join("book-1.jpg").exists() && dir.path().join("book-3.jpg").exists());

    // A command given a path writes without asking.
    std::fs::write(&other, b"other content").unwrap();
    let out = dir.path().join("book.jpg").to_string_lossy().into_owned();
    app.run("app.exportImages", json!({"path": out, "ppi": 72})).unwrap();
    assert_eq!(asked.borrow().len(), 2, "no question");
    assert!(std::fs::read(&other).unwrap().starts_with(b"\xFF\xD8"));
}

/// One image goes to the very file the Save panel confirmed, so replacing it is not asked about a second time.
#[test]
fn export_images_of_one_page_does_not_ask_again_about_the_chosen_file() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 3, "facingPages": false, "width": 100, "height": 50})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("book.jpg");
    std::fs::write(&out, b"other content").unwrap();
    let asked = std::rc::Rc::new(std::cell::RefCell::new(0));
    let (path, counter) = (out.to_string_lossy().into_owned(), asked.clone());
    app.answer_dialogs(move |request: &craft_dialogs::Request| match request {
        craft_dialogs::Request::File(_) => craft_dialogs::Answer::Saved { path: path.clone().into(), filter: None },
        craft_dialogs::Request::Message(_) => {
            *counter.borrow_mut() += 1;
            craft_dialogs::Answer::Message(craft_dialogs::MessageResult::No)
        }
    });
    app.run("app.exportImages", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("ppi".into(), json!("72"));
    d.fields.insert("pages".into(), json!("2"));
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(*asked.borrow(), 0, "no second question about the file the panel chose");
    assert!(std::fs::read(&out).unwrap().starts_with(b"\xFF\xD8"), "the file is written");
}

/// The page range starts as the pages selected in the Pages panel, one page included.
#[test]
fn export_images_range_starts_as_the_selected_pages() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", &json!({"pages": 3, "facingPages": false, "width": 100, "height": 50})).unwrap();
    app.run("app.exportImages", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("pages"), "all", "nothing selected: all pages");
    let st = app.session.active().unwrap();
    let id = st.doc.pages().nth(1).map(|(_, _, p)| p.id).unwrap();
    app.ui.pages_selection = Some(crate::state::PagesSelection {
        uid: st.uid,
        identity_epoch: st.identity_epoch,
        removal_seq: st.page_removal_seq,
        checked_revision: st.revision,
        pages: vec![id],
        anchor: Some(id),
    });
    app.run("app.exportImages", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("pages"), "2");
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
    // Placed 300 pt wide, the 440 px image is 106 ppi, below every preset's downsampling threshold (150 ppi at lowest).
    let b64_feather = make_checker_png_b64(440);

    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let blended = app.run("file.place", json!({"base64": &b64_blend, "name": "blend.png", "x": 36, "y": 36, "width": 200})).unwrap()["id"].clone();
    app.run("object.effects", json!({"ids": [blended], "blend": "Multiply"})).unwrap();
    let feathered =
        app.run("file.place", json!({"base64": &b64_feather, "name": "grad.png", "x": 260, "y": 36, "width": 300})).unwrap()["id"].clone();
    app.run("object.gradientFeather", json!({"ids": [feathered], "from": [260, 186], "to": [560, 186]})).unwrap();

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
    confirm(&mut app).unwrap();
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
    confirm(&mut app).unwrap();
    app.settle_dialogs();

    // 5. Explicit global flattener via Edit › Transparency Flattener Presets must also not flatten Interactive PDF.
    app.run("app.flattener", json!({"preset": "low"})).unwrap();
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    confirm(&mut app).unwrap();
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
    let ctx = crate::test_window::context();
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
    let mut h = crate::test_window::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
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
    use egui_kittest::kittest::Queryable;
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [36, 36, 560, 700], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    app.run("swatch.create", json!({"name": "Eyedrop Red", "color": {"c": 0, "m": 100, "y": 100, "k": 0}})).unwrap();
    app.run("object.fill", json!({"ids": [id], "swatch": "Eyedrop Red"})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#000000"})));
    let mut h = crate::test_window::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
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
    let from = h.get_by_role_and_label(egui::accesskit::Role::Button, "Sample color from the screen").rect().center();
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
    let field = picker_area(&h, "Blue and green").center();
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

/// A click on the Color Picker's eyedropper samples the screen, outside the app too, and Add RGB Swatch keeps the
/// sampled colour as an RGB swatch, its values unconverted.
#[test]
fn the_color_pickers_eyedropper_click_samples_the_screen_into_an_rgb_swatch() {
    use egui_kittest::kittest::Queryable;
    let sample = craft_theme::Srgba::rgb(0.2, 0.4, 0.8);
    let services =
        crate::Services { screen_capture: Some(Box::new(move || Box::new(craft_color_ui::ui::StillCapture::color(sample)))), ..Default::default() };
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#000000", "model": "rgb", "rgb": [0, 0, 0]})));
    let mut h = crate::test_window::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Sample color from the screen").click();
    h.run_steps(4);
    let picked = picked_of(h.state().ui.dialog.as_ref().expect("the picker stays open"));
    for (got, want) in picked.rgb.iter().zip([sample.r, sample.g, sample.b]) {
        assert!((got - want).abs() < 1.0 / 255.0, "{:?} vs {sample:?}", picked.rgb);
    }
    let before = h.state().session.active().unwrap().doc.swatches.len();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Add RGB Swatch").click();
    h.run_steps(2);
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.swatches.len(), before + 1);
    let designcraft_color::swatch::SwatchValue::Color { color: designcraft_color::Color::Rgb { r, g, b }, .. } = doc.swatches.last().unwrap().value
    else {
        panic!("an RGB swatch: {:?}", doc.swatches.last())
    };
    for (got, want) in [r, g, b].iter().zip([sample.r, sample.g, sample.b]) {
        assert!((got - want).abs() < 1.0 / 255.0, "{:?} vs {sample:?}", [r, g, b]);
    }
    // A pick asked for by a picker that another replaces before the capture starts is dropped.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Sample color from the screen").click();
    h.run_steps(1);
    h.state_mut().ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#000000", "model": "rgb", "rgb": [0, 0, 0]})));
    h.run_steps(4);
    assert_eq!(h.state().ui.dialog.as_ref().expect("the new picker is open").s("hex"), "#000000", "the new picker keeps its colour");
}

/// The Color Picker laid out as InDesign's: a field and a slider for the component whose radio
/// is on, the new colour over the old one, and the values in every space.
#[test]
fn the_color_picker_keeps_a_typed_cmyk_value_the_colour_shown_does_not_change_with() {
    use table_layout_kit as kit;
    let mut app = kit::app(1, false);
    // A CMYK colour: the picker keeps its inks (the draft's `model` names them) while they give the colour it shows.
    let hex = designcraft_color::Color::Cmyk { c: 0.0, m: 0.0, y: 0.0, k: 1.0 }.to_hex();
    app.ui.dialog =
        Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": hex, "model": "cmyk", "cmyk": [0.0, 0.0, 0.0, 100.0], "text": false})));
    let mut h = kit::harness_sized(app, egui::vec2(1400.0, 900.0));
    // A C typed at 100% K is kept, whether or not the colour shown changes with it.
    let rgb = kit::draft(&h).fields.get("rgb").cloned();
    kit::type_and_commit(&mut h, "Cyan", 0, "50");
    let d = kit::draft(&h);
    assert_eq!(d.fields["cmyk"], json!([50.0, 0.0, 0.0, 100.0]), "rgb {:?} (was {rgb:?})", d.fields.get("rgb"));
    assert!(d.b("edited"));
}

/// The colour area of the Color Picker named by its two components (the Red mode's is "Blue and green").
fn picker_area(h: &egui_kittest::Harness<'_, DesignApp>, name: &str) -> egui::Rect {
    use egui_kittest::kittest::Queryable;
    h.query_all_by_label(name)
        .map(|n| n.rect())
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("no colour area named {name:?}"))
}

#[test]
fn the_color_picker_picks_on_its_field_and_slider_and_adds_a_cmyk_swatch() {
    use egui_kittest::kittest::Queryable;
    use table_layout_kit as kit;
    let mut app = kit::app(1, false);
    app.run("frame.create", json!({"rect": [72, 72, 200, 200], "shape": "rectangle"})).unwrap();
    app.run("object.color", json!({"color":designcraft_color::Color::from_hex("#7c1315").unwrap(),"target":"fill"})).unwrap();
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false})));
    let mut h = kit::harness_sized(app, egui::vec2(1400.0, 900.0));
    // R at first: R up the slider, B across and G up the field.
    let field = picker_area(&h, "Blue and green");
    kit::click_at(&mut h, egui::pos2(field.right() - 1.0, field.top() + 1.0));
    let p = picked_of(kit::draft(&h));
    assert!((p.rgb[0] - 124.0 / 255.0).abs() < 0.01 && p.rgb[1] > 0.97 && p.rgb[2] > 0.97, "{p:?}: R kept, G and B full");
    // The slider sets R alone.
    let slider = h.get_by_role_and_label(egui::accesskit::Role::Slider, "Red").rect();
    kit::click_at(&mut h, egui::pos2(slider.center().x, slider.bottom() - 1.0));
    let p = picked_of(kit::draft(&h));
    assert!(p.rgb[0] < 0.02 && p.rgb[1] > 0.97, "{p:?}");
    // Hue on the slider: the field is saturation across, brightness up.
    store_picked(h.state_mut().ui.dialog.as_mut().unwrap(), &Picked::from_rgb([124.0 / 255.0, 19.0 / 255.0, 21.0 / 255.0], 0.0));
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("component".into(), json!("h"));
    kit::steps(&mut h, 2);
    let field = picker_area(&h, "Saturation and brightness");
    kit::click_at(&mut h, egui::pos2(field.left() + 1.0, field.top() + 1.0));
    let p = picked_of(kit::draft(&h));
    assert!(p.hsb[1] < 0.02 && p.hsb[2] > 0.98 && (p.hsb[0] - 359.0).abs() < 2.0, "{p:?}: no saturation, full brightness, the hue kept");
    // Lab shows its own view.
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("component".into(), json!("l"));
    kit::steps(&mut h, 2);
    let _ = picker_area(&h, "Green-red and blue-yellow");
    // Add CMYK Swatch adds the colour as a CMYK swatch; OK applies it.
    store_picked(h.state_mut().ui.dialog.as_mut().unwrap(), &Picked::from_rgb([124.0 / 255.0, 19.0 / 255.0, 21.0 / 255.0], 0.0));
    kit::steps(&mut h, 2);
    let before = h.state().session.active().unwrap().doc.swatches.len();
    kit::click(&mut h, &[egui::accesskit::Role::Button], "Add CMYK Swatch", 0);
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.swatches.len(), before + 1);
    assert!(matches!(
        doc.swatches.last().unwrap().value,
        designcraft_color::swatch::SwatchValue::Color { color: designcraft_color::Color::Cmyk { .. }, .. }
    ));
    // The percentages the C/M/Y/K fields show, exactly (not the colour converted back).
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("cmyk".into(), json!([0.0, 50.0, 100.0, 0.0]));
    kit::steps(&mut h, 2);
    kit::click(&mut h, &[egui::accesskit::Role::Button], "Add CMYK Swatch", 0);
    let doc = &h.state().session.active().unwrap().doc;
    let designcraft_color::swatch::SwatchValue::Color { color: designcraft_color::Color::Cmyk { c, m, y, k }, .. } =
        doc.swatches.last().unwrap().value
    else {
        panic!("a CMYK swatch")
    };
    assert_eq!([c, m, y, k].map(|v| (v * 100.0).round()), [0.0, 50.0, 100.0, 0.0]);
    // Its own OK applies it.
    kit::click(&mut h, &[egui::accesskit::Role::Button], "OK", 0);
    assert!(h.state().ui.dialog.is_none(), "OK closes it");
    let st = h.state().session.active().unwrap();
    let id = st.selection.items[0];
    let fill = st.doc.item(id).unwrap().fill.swatch.clone();
    assert_eq!(st.doc.resolve_color(&fill, 1.0).unwrap().to_hex(), "#7c1315");
}

/// The Color Picker reopens on the component it was left on, and the choice survives the
/// preferences file; an opener that names a component still gets it.
#[test]
fn the_color_picker_remembers_its_component() {
    use egui::accesskit::Role;
    use table_layout_kit as kit;
    let mut app = kit::app(1, false);
    app.run("frame.create", json!({"rect": [72, 72, 200, 200], "shape": "rectangle"})).unwrap();
    assert_eq!(app.ui.color_picker_component, "r", "R at first, as before");
    app.ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false})));
    let mut h = kit::harness_sized(app, egui::vec2(1400.0, 900.0));
    assert_eq!(kit::draft(&h).s("component"), "r");
    kit::click(&mut h, &[Role::RadioButton], "Hue", 0);
    assert_eq!(kit::draft(&h).s("component"), "h");
    assert_eq!(h.state().ui.color_picker_component, "h", "the choice is kept outside the dialog");
    kit::click(&mut h, &[Role::Button], "Cancel", 0);
    assert!(h.state().ui.dialog.is_none());
    // Reopened: H, not R.
    h.state_mut().ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false})));
    kit::steps(&mut h, 3);
    assert_eq!(kit::draft(&h).s("component"), "h");
    kit::click(&mut h, &[Role::Button], "Cancel", 0);
    // An opener's own choice wins.
    h.state_mut().ui.dialog = Some(Dialog::new("colorPicker", json!({"target": "fill", "hex": "#7c1315", "text": false, "component": "l"})));
    kit::steps(&mut h, 3);
    assert_eq!(kit::draft(&h).s("component"), "l");
    // Saved with the preferences, and read back; a file without it is R.
    let saved = serde_json::to_vec(&h.state().ui).unwrap();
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

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn toc_dialog_scope_membership_remote_styles_and_saved_preselection() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    open_toc(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("scope"), "currentDocument");
    assert!(!d.b("bookAvailable"));
    app.ui.dialog = None;
    app.run("style.paragraph.create", json!({"name": "Remote Only"})).unwrap();
    app.run("file.saveAs", json!({"path": dir.path().join("remote.designcraft")})).unwrap();
    app.run("file.close", json!({})).unwrap();
    app.run("file.new", json!({})).unwrap();
    app.run("file.saveAs", json!({"path": dir.path().join("toc.designcraft")})).unwrap();
    app.run("book.new", json!({"path": dir.path().join("test.dcbook")})).unwrap();
    for name in ["toc.designcraft", "remote.designcraft"] {
        app.run("book.add", json!({"path": dir.path().join(name)})).unwrap();
    }
    app.run("file.close", json!({})).unwrap();
    app.run("book.paginate", json!({})).unwrap();
    app.run("file.open", json!({"path": dir.path().join("toc.designcraft")})).unwrap();
    open_toc(&mut app);
    let mut d = app.ui.dialog.take().unwrap();
    assert!(d.b("bookAvailable"));
    assert!(!d.fields["styles"].as_array().unwrap().contains(&json!("Remote Only")));
    d.fields.insert("scope".into(), json!("entireBook"));
    refresh_toc_sources(&mut app, &mut d);
    assert!(d.fields["styles"].as_array().unwrap().contains(&json!("Remote Only")));
    assert!(!d.fields["localStyles"].as_array().unwrap().contains(&json!("Remote Only")), "output styles remain local");
    d.fields.insert("included".into(), json!([{"style":"Remote Only", "level":2, "sort":true}]));
    let params = toc_params(&app, &d);
    assert_eq!(params["scope"], "entireBook");
    assert_eq!(params["createBookmarks"], false, "chapter-local destinations cannot become bookmarks in the TOC document");
    assert!(params["entries"][0].get("sort").is_none(), "UI cannot request global Book sorting");
    app.ui.status = "previous failed attempt".into();
    app.ui.dialog = Some(d);
    assert_eq!(confirm(&mut app).unwrap()["pendingSave"], true);
    assert!(app.ui.status.is_empty());
    assert!(app.session.doc().unwrap().is_dirty());
    open_toc(&mut app);
    let mut d = app.ui.dialog.take().unwrap();
    assert_eq!(d.s("scope"), "entireBook");
    assert!(d.fields["styles"].as_array().unwrap().contains(&json!("Remote Only")));
    d.fields.insert("scope".into(), json!("currentDocument"));
    refresh_toc_sources(&mut app, &mut d);
    assert!(!d.fields["styles"].as_array().unwrap().contains(&json!("Remote Only")));
    app.run("book.save", json!({})).unwrap();
    app.run("book.close", json!({})).unwrap();
    open_toc(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("scope"), "entireBook", "saved scope is retained even without its Book");
    assert!(!d.b("bookAvailable"));
    assert!(d.s("status").contains("Book"));
}

#[test]
fn toc_dialog_keeps_its_draft_when_an_entire_book_style_is_picked_without_a_book() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let doc = std::sync::Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
    doc.toc_styles.push(designcraft_doc::TocStyle {
        name: "Whole book".into(),
        title: "Book contents".into(),
        title_style: None,
        entries: Vec::new(),
        page_numbers: true,
        create_bookmarks: false,
        scope: designcraft_doc::TocScope::EntireBook,
        idml_include_book_documents: None,
    });
    open_toc(&mut app);
    let mut d = app.ui.dialog.take().unwrap();
    assert!(!d.b("bookAvailable"));
    d.fields.insert("title".into(), json!("My draft"));
    toc_pick_style(&mut app, &mut d, "Whole book");
    assert_eq!(d.s("title"), "My draft", "the draft stays");
    assert_ne!(d.s("tocStyle"), "Whole book", "the style is not taken");
    assert_eq!(d.s("scope"), "currentDocument");
    assert!(!d.s("status").is_empty(), "and the status says why");
}

/// The course's chapter 40: Paragraph Border's four weights are linked as InDesign's, so a
/// side typed in sets all four; with the link off ("Make all settings the same") a side is set
/// alone, as the lesson gives the border only a thick left side. The corners link the same way.
#[test]
fn paragraph_border_sides_and_corners_link_as_indesigns() {
    use table_layout_kit as kit;
    let (mut app, _) = ruled_paragraph();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "border", "p.borderOn": true})));
    let mut h = kit::harness_sized(app, egui::vec2(1400.0, 1000.0));
    let field = |h: &egui_kittest::Harness<'static, DesignApp>, key: &str| kit::draft(h).fields.get(&format!("p.{key}")).cloned().unwrap_or_default();
    // The four weights start the same, so linked: Top sets them all.
    kit::type_and_commit(&mut h, "Top:", 0, "3");
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 3.0, 3.0, 3.0]));
    // The link of the weights (0), corners (1) or offsets (2), in reading order.
    let link = |h: &mut egui_kittest::Harness<'static, DesignApp>, n: usize| {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut links: Vec<egui::Rect> = h
            .query_all_by_label("Make all settings the same")
            .filter(|node| kit::TOGGLE.contains(&node.accesskit_node().role()))
            .map(|node| node.rect())
            .collect();
        assert_eq!(links.len(), 3, "weights, corners and offsets each have a link");
        // Top to bottom on the page: the weights', the corners', the offsets'.
        links.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
        kit::click_at(h, links[n].center());
    };
    // Unlinked, Left alone takes 10 pt.
    link(&mut h, 0);
    assert_eq!(
        kit::draft(&h).fields.get("_linked.p.borderWeights").or(kit::draft(&h).fields.get("_linked.borderWeights")),
        Some(&json!(false)),
        "the click turned the weights' link off: {:?}",
        kit::draft(&h).fields.keys().filter(|k| k.contains("link")).collect::<Vec<_>>()
    );
    kit::type_and_commit(&mut h, "Left:", 0, "10");
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 10.0, 3.0, 3.0]));
    // Linked again, the four take Top's weight; unlinked once more for the thick left side.
    link(&mut h, 0);
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 3.0, 3.0, 3.0]));
    link(&mut h, 0);
    kit::type_and_commit(&mut h, "Left:", 0, "10");
    assert_eq!(field(&h, "borderWeights"), json!([3.0, 10.0, 3.0, 3.0]));
    // The corners start the same too: Top Left's size goes to all four.
    kit::type_and_commit(&mut h, "Top Left Corner", 0, "0p4");
    let corners = field(&h, "borderCorners");
    assert!((0..4).all(|i| corners[i]["size"] == json!(4.0)), "{corners}");
    // Unlinked, Top Right alone takes 0p8; linked again, all four take Top Left's 4 pt.
    link(&mut h, 1);
    kit::type_and_commit(&mut h, "Top Right Corner", 0, "0p8");
    assert_eq!(field(&h, "borderCorners")[1]["size"], json!(8.0));
    assert_eq!(field(&h, "borderCorners")[0]["size"], json!(4.0));
    link(&mut h, 1);
    let corners = field(&h, "borderCorners");
    assert!((0..4).all(|i| corners[i] == corners[0] && corners[i]["size"] == json!(4.0)), "{corners}");
    confirm(h.state_mut()).unwrap();
    let style = h.state().session.doc().unwrap().doc.styles.para("Ruled Child").cloned().unwrap();
    assert_eq!(style.para.border_weights, Some([3.0, 10.0, 3.0, 3.0]));
}

/// The course's chapter 41: Paragraph Shading as InDesign's. The page is the one the section list has chosen;
/// the tint has Overprint beside it; the corners are a two-by-two grid whose shape menus show
/// the shapes. The lesson rounds the top two corners at 10 pt, unlinked, and moves the
/// offsets.
#[test]
fn paragraph_shading_page_is_laid_out_as_indesigns() {
    use designcraft_geom::corners::CornerShape;
    use table_layout_kit as kit;
    let (mut app, _) = ruled_paragraph();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "shading", "p.shadingOn": true})));
    let mut h = kit::harness_sized(app, egui::vec2(1400.0, 1000.0));
    let field = |h: &egui_kittest::Harness<'static, DesignApp>, key: &str| kit::draft(h).fields.get(&format!("p.{key}")).cloned().unwrap_or_default();
    // The section list names the page it shows (the framework dialog has no separate page heading).
    assert!(kit::shows(&h, "Paragraph Shading"), "the section list names the page");
    kit::click(&mut h, kit::TOGGLE, "Overprint", 0);
    assert_eq!(field(&h, "shadingOverprint"), json!(true));
    // The corners' link (0) and the offsets' (1).
    let link = |h: &mut egui_kittest::Harness<'static, DesignApp>, n: usize| {
        use egui_kittest::kittest::{NodeT, Queryable};
        let links = h.query_all_by_label("Make all settings the same").filter(|node| kit::TOGGLE.contains(&node.accesskit_node().role())).count();
        assert_eq!(links, 2, "corners and offsets each have a link");
        kit::click(h, kit::TOGGLE, "Make all settings the same", n);
    };
    link(&mut h, 0);
    for corner in ["Top Left Corner", "Top Right Corner"] {
        kit::type_and_commit(&mut h, corner, 0, "10 pt");
        kit::pick(&mut h, &format!("{corner} Corner Shape"), "Rounded");
    }
    let corners: [designcraft_geom::corners::Corner; 4] = serde_json::from_value(field(&h, "shadingCorners")).unwrap();
    assert_eq!(
        corners.map(|c| (c.shape, c.size)),
        [(CornerShape::Rounded, 10.0), (CornerShape::Rounded, 10.0), (CornerShape::None, 0.0), (CornerShape::None, 0.0)]
    );
    // The offsets, unlinked: Top alone.
    link(&mut h, 1);
    kit::type_and_commit(&mut h, "Top:", 0, "3 pt");
    assert_eq!(field(&h, "shadingOffsets"), json!([3.0, 0.0, 0.0, 0.0]));
    confirm(h.state_mut()).unwrap();
    let style = h.state().session.doc().unwrap().doc.styles.para("Ruled Child").cloned().unwrap();
    assert_eq!((style.para.shading_on, style.para.shading_overprint), (Some(true), Some(true)));
    assert_eq!(style.para.shading_corners.map(|c| c[1].shape), Some(CornerShape::Rounded));
}

/// The course's chapter 20: a paragraph style's rule below becomes wavy, 3 pt, with a gap
/// colour, from Paragraph Rules › Type and Gap Color.
#[test]
fn paragraph_style_rules_take_a_type_and_a_gap_colour() {
    let (mut app, _) = ruled_paragraph();
    let ctx = crate::test_window::context();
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
    use egui_kittest::kittest::{NodeT, Queryable};
    let (mut app, _) = ruled_paragraph();
    app.run(
        "style.paragraph.edit",
        json!({"name": "Ruled Child", "para": {"ruleBelow": {"type": {"kind": "dashed", "pattern": [4.0, 2.0]}, "gapColor": "[Paper]"}}}),
    )
    .unwrap();
    app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Ruled Child", "section": "rules", "rule": "ruleBelow"})));
    let h = table_layout_kit::harness_sized(app, egui::vec2(1400.0, 1000.0));
    let field = h.query_all_by_label("Gap Tint:").find(|n| table_layout_kit::FIELD.contains(&n.accesskit_node().role())).and_then(|n| n.value());
    // The field spells its unit with or without a space ("100%", "100 %"): what it shows is the whole 100.
    assert_eq!(field.map(|text| text.split_whitespace().collect::<String>()).as_deref(), Some("100%"));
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

/// The marks preview starts where the footnotes do: at Start At.
#[test]
fn footnote_options_preview_starts_at_start_at() {
    let d = Dialog::new("footnoteOptions", json!({"customMarks": {"marks": [{"text": "*"}, {"text": "\u{2020}"}], "after": "repeat"}, "startAt": 2}));
    assert_eq!(marks_preview(&d)[..3], ["\u{2020}", "*", "\u{2020}"]);
}

/// A mark whose character style was deleted saves with none of its own when the marks change,
/// instead of the command refusing the style after the dialog has closed.
#[test]
fn footnote_options_dialog_drops_a_deleted_mark_style() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("style.character.create", json!({"name": "Music"})).unwrap();
    app.run("footnote.options", json!({"customMarks": {"marks": [{"text": "\u{266B}", "charStyle": "Music"}]}})).unwrap();
    app.run("style.character.delete", json!({"name": "Music", "replaceWith": designcraft_doc::NO_CHAR_STYLE})).unwrap();
    app.run("app.footnoteOptionsDialog", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("markCount".into(), json!(2));
    d.fields.insert("mark.1.text".into(), json!("\u{266A}"));
    d.fields.insert("mark.1.charStyle".into(), json!(designcraft_doc::NO_CHAR_STYLE));
    confirm(&mut app).unwrap();
    let marks = app.session.doc().unwrap().doc.footnote_options.custom_marks.clone().unwrap().marks;
    let got: Vec<(&str, &str)> = marks.iter().map(|m| (m.text.as_str(), m.char_style.as_str())).collect();
    assert_eq!(got, [("\u{266B}", designcraft_doc::NO_CHAR_STYLE), ("\u{266A}", designcraft_doc::NO_CHAR_STYLE)]);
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

/// A size that does not read as a measure is refused rather than replaced by a 72 pt default: the click makes no frame,
/// the dialog says why and stays open to be fixed. The framework's OK waits on the same draft while it is typed
/// (`rectangle_ok_waits_while_a_size_does_not_parse`, simple_forms); this is the path the control channel takes.
#[test]
fn frame_size_confirm_refuses_a_size_that_does_not_parse() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    for (field, value) in [("width", "abc"), ("height", "12+")] {
        let mut d = frame_size_dialog(&app, json!({"width": 72.0, "height": 72.0}));
        d.fields.insert(field.into(), json!(value));
        app.ui.dialog = Some(d);
        assert!(confirm(&mut app).is_err(), "{value:?} is no {field}");
        let d = app.ui.dialog.as_ref().expect("the dialog stays open to be fixed");
        assert_eq!(d.id, "frameSize");
        assert!(d.s("status").contains("valid width and height"), "the status says what to enter: {:?}", d.s("status"));
        assert_eq!(app.session.doc().unwrap().doc, before, "no frame is made for {value:?}");
    }
    // A size that does read as a measure still makes the frame, in the unit the dialog showed.
    app.ui.dialog = Some(frame_size_dialog(&app, json!({"width": 72.0, "height": 72.0})));
    confirm(&mut app).unwrap();
    let after = &app.session.doc().unwrap().doc;
    let added: Vec<_> = after.spreads[0].items.iter().filter(|i| !before.spreads[0].items.iter().any(|b| b.id == i.id)).collect();
    assert_eq!(added.len(), 1, "one frame");
    let b = added[0].bounds();
    assert!((b.width() - 72.0).abs() < 0.01 && (b.height() - 72.0).abs() < 0.01, "{b:?}");
}

/// A layout the generic layout form picks reaches the command by its name, even a name that reads as a number: a layout
/// named "0" is that layout, not the document's first.
#[test]
fn generic_layout_form_sends_a_numeric_layout_name_as_the_name() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":400,"height":600,"pages":1})).unwrap();
    app.run("layout.createAlternate", json!({"name":"0","width":300,"height":500})).unwrap();
    let names = |app: &DesignApp| app.session.doc().unwrap().doc.layouts().iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    let before = names(&app);
    assert_eq!(before.len(), 2);
    assert_eq!(before[1], "0");
    // The picker stores the name as the draft's text, as the form does.
    app.ui.dialog = Some(Dialog::new("cmd:layout.alternate.options", json!({"layout":"0","name":"Zero"})));
    confirm(&mut app).unwrap();
    let after = names(&app);
    assert_eq!(after[0], before[0], "the first layout is not the one named \"0\"");
    assert_eq!(after[1], "Zero", "the layout named \"0\" is renamed");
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

/// File › Export PDF (Interactive)… shows its options before it asks where to save, as Export
/// PDF does, and Export As › Spreads puts each spread of a facing-pages document on one PDF page.
/// It went straight to the save dialog and always wrote single pages (#2756).
#[test]
fn interactive_pdf_export_asks_for_options_and_exports_spreads() {
    use super::table_layout_kit as kit;
    use egui::accesskit::Role;
    use std::sync::{Arc, Mutex};
    let mut app = kit::app(4, true);
    let written: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = written.clone();
    app.services.write = Some(Box::new(move |_: &str, b: &[u8]| {
        *sink.lock().unwrap() = b.to_vec();
        Ok(())
    }));
    let dir = tempfile::tempdir().unwrap();
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(dir.path().join("out.pdf").to_string_lossy().into_owned())));
    // Pages, as before: four PDF pages.
    crate::menus::activate(&mut app, "app.exportInteractivePdf", &Value::Null);
    app.settle_dialogs();
    assert!(written.lock().unwrap().is_empty(), "nothing is written before the options are confirmed");
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("interactivePdfExport"));
    let mut h = kit::harness(app);
    kit::click(&mut h, &[Role::Button], "OK", 0);
    h.state_mut().settle_dialogs();
    assert!(h.state().ui.dialog.is_none());
    let pages = std::mem::take(&mut *written.lock().unwrap());
    assert_eq!(designcraft_render::pdf_page_count(&pages), Some(4), "pages by default");
    // Spreads: page 1, pages 2 and 3 side by side, page 4.
    kit::reopen(&mut h, "app.exportInteractivePdf");
    kit::click(&mut h, &[Role::RadioButton], "Spreads", 0);
    assert!(kit::draft(&h).b("spreads"));
    kit::click(&mut h, &[Role::Button], "OK", 0);
    h.state_mut().settle_dialogs();
    let spreads = std::mem::take(&mut *written.lock().unwrap());
    assert_eq!(designcraft_render::pdf_page_count(&spreads), Some(3), "one PDF page per spread");
    let width = |i: usize| designcraft_render::pdf_page_box(&spreads, i, "trim").unwrap().2;
    assert!((width(1) - 2.0 * width(0)).abs() < 0.5, "the middle spread is two pages wide: {} and {}", width(0), width(1));
}

/// Without a path, the command's options the dialog does not show reach the export as given: an
/// explicit `flatten` still flattens, and `title` names the file the save dialog proposes, as they
/// do with a path.
#[test]
fn interactive_pdf_export_dialog_keeps_the_callers_other_options() {
    use std::sync::{Arc, Mutex};
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "flyer"})).unwrap();
    let png = make_checker_png_b64(400);
    let blended = app.run("file.place", json!({"base64": png, "name": "blend.png", "x": 36, "y": 36, "width": 200})).unwrap()["id"].clone();
    app.run("object.effects", json!({"ids": [blended], "blend": "Multiply"})).unwrap();
    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let sink = writes.clone();
    app.services.write = Some(Box::new(move |_: &str, bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }));
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = asked.clone();
    app.answer_dialogs(move |request| {
        let craft_dialogs::Request::File(dialog) = request else { return craft_dialogs::Answer::Cancelled };
        seen.lock().unwrap().push(dialog.file_name.clone().unwrap_or_default());
        craft_dialogs::Answer::Saved { path: "/tmp/interactive-options-test.pdf".into(), filter: None }
    });
    app.run("app.exportInteractivePdf", json!({"flatten": "low", "title": "Requested"})).unwrap();
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(*asked.lock().unwrap(), ["Requested.pdf", "flyer.pdf"], "the title names the file, else the document");
    let pdfs = writes.lock().unwrap();
    assert_eq!(pdfs.len(), 2);
    assert!(!String::from_utf8_lossy(&pdfs[0]).contains("/Width 400"), "an explicit flatten still flattens");
    assert!(String::from_utf8_lossy(&pdfs[1]).contains("/Width 400"), "without one, transparency stays live");
}

/// Without a path, explicit overrides of the export's defaults (`flatten: 300`, `bleed: false`,
/// `tagged: false`) reach `file.exportPdf` as given, as they do with a path: OK overlays only the
/// options the dialog owns. The save dialog proposes the name Export PDF… does: `title`, else the
/// name the document's last PDF export saved under (#2712), else the document's name.
#[test]
fn interactive_pdf_export_dialog_keeps_explicit_overrides_and_the_name_precedence() {
    use std::sync::{Arc, Mutex};
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "flyer"})).unwrap();
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Ok(())));
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = asked.clone();
    app.answer_dialogs(move |request| {
        let craft_dialogs::Request::File(dialog) = request else { return craft_dialogs::Answer::Cancelled };
        seen.lock().unwrap().push(dialog.file_name.clone().unwrap_or_default());
        craft_dialogs::Answer::Saved { path: "/tmp/interactive-overrides-saved.pdf".into(), filter: None }
    });
    // What the engine took for the last PDF export.
    let sent = |app: &crate::DesignApp| app.session.journal.iter().rev().find(|c| c.0 == "file.exportPdf").expect("the export ran").1.clone();

    let overrides = json!({"flatten": 300, "bleed": false, "tagged": false});
    let mut with_path = overrides.clone();
    with_path["path"] = json!("/tmp/interactive-overrides.pdf");
    app.run("app.exportInteractivePdf", with_path).unwrap();
    let direct = sent(&app);
    assert_eq!((&direct["flatten"], &direct["bleed"], &direct["tagged"]), (&json!(300), &json!(false), &json!(false)));

    let mut titled = overrides.clone();
    titled["title"] = json!("Requested");
    let through_dialog = |app: &mut crate::DesignApp, given: &Value, name: &str| {
        app.run("app.exportInteractivePdf", given.clone()).unwrap();
        assert!(app.ui.dialog.is_some(), "{given}: the options come first");
        confirm(app).unwrap();
        app.settle_dialogs();
        assert_eq!(asked.lock().unwrap().last().map(String::as_str), Some(name), "{given}: the name proposed");
        let sent = sent(app);
        for key in ["flatten", "bleed", "tagged", "pageLayout", "view", "bookmarksPanel", "media"] {
            assert_eq!(sent.get(key), direct.get(key), "{given}: `{key}` as with a path");
        }
        assert_eq!(sent.get("title"), given.get("title"), "{given}: the title reaches the export");
    };
    // Nothing exported under a name of its own yet: the document's name.
    through_dialog(&mut app, &overrides, "flyer.pdf");
    // A regular Export PDF remembers the name it saved under, and the next proposal is that name,
    // after a supplied title.
    crate::menus::export_pdf(&mut app, &json!({"path": "/tmp/Proof.pdf"})).unwrap();
    assert_eq!(app.pdf_export_name(), Some("Proof.pdf"));
    through_dialog(&mut app, &titled, "Requested.pdf");
    through_dialog(&mut app, &overrides, "Proof.pdf");
    assert_eq!(asked.lock().unwrap().len(), 3, "one save dialog for each export without a path");
    assert_eq!(app.pdf_export_name(), Some("Proof.pdf"), "the interactive writes leave the remembered name in place");
}

/// Range with nothing typed selects no page: OK refuses it, saying why, rather than exporting
/// every page, and so does a range seeded empty by the command.
#[test]
fn interactive_pdf_export_refuses_range_with_no_pages_typed() {
    let mut app = test_app();
    for seeded in [json!(""), json!([""]), json!("  ")] {
        app.run("app.exportInteractivePdf", json!({"pages": seeded})).unwrap();
        assert!(confirm(&mut app).is_err(), "{seeded}");
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.id, INTERACTIVE_PDF_EXPORT, "{seeded}: still open");
        assert_eq!(d.s("status"), "nothing to export (no pages selected)", "{seeded}");
        cancel(&mut app);
    }
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("range".into(), json!("range"));
    assert!(confirm(&mut app).is_err());
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "nothing to export (no pages selected)");
    cancel(&mut app);
}

/// An `advanceSeconds` that is not a positive number is not dropped: the dialog opens with Flip
/// Pages Every on and the value as given, and OK refuses it, saying why.
#[test]
fn interactive_pdf_export_refuses_a_bad_seeded_flip_time() {
    let mut app = test_app();
    for (bad, shown) in [(json!(0), "0"), (json!(-2), "-2"), (json!("soon"), "soon")] {
        app.run("app.exportInteractivePdf", json!({"advanceSeconds": bad})).unwrap();
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!((d.b("flip"), d.s("seconds")), (true, shown.to_string()), "{bad}");
        assert!(confirm(&mut app).is_err(), "{bad}");
        let d = app.ui.dialog.as_ref().unwrap();
        assert!(d.s("status").contains("Flip Pages Every"), "{bad}: says why");
        cancel(&mut app);
    }
}

/// Export to Interactive PDF starts from the options the command was given, and a flip time
/// that is not a positive number keeps the dialog open, saying why, without asking for a file.
#[test]
fn interactive_pdf_export_options_seed_and_refuse_a_bad_flip_time() {
    let mut app = test_app();
    app.run("app.exportInteractivePdf", json!({"spreads": true, "pages": "1", "advanceSeconds": 3})).unwrap();
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.id.as_str(), d.b("spreads"), d.s("range"), d.s("pages")), (INTERACTIVE_PDF_EXPORT, true, "range".into(), "1".into()));
    assert_eq!((d.b("flip"), d.s("seconds"), d.s("pageLayout")), (true, "3".into(), "single".into()));
    for bad in ["0", "-2", "soon", "inf", "NaN"] {
        app.ui.dialog.as_mut().unwrap().fields.insert("seconds".into(), json!(bad));
        assert!(confirm(&mut app).is_err(), "{bad}");
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.id, INTERACTIVE_PDF_EXPORT, "{bad}: still open");
        assert!(d.s("status").contains("Flip Pages Every"), "{bad}: says why");
    }
    cancel(&mut app);
    app.run("app.exportInteractivePdf", json!({"pages": [2, 3], "bookmarksPanel": false})).unwrap();
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("pages"), "2,3");
    assert_eq!(d.fields["base"]["bookmarksPanel"], json!(false));
    cancel(&mut app);
}

#[test]
fn interactive_pdf_export_keeps_explicit_nulls_and_hidden_options() {
    let mut app = test_app();
    app.services.write = Some(Box::new(|_, _| Ok(())));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/interactive-null-options.pdf".into())));
    let sent = |app: &crate::DesignApp| app.session.journal.iter().rev().find(|c| c.0 == "file.exportPdf").unwrap().1.clone();
    for given in [
        json!({"view": null, "pageLayout": null, "bookmarksPanel": null, "media": null}),
        json!({"view": null, "pageLayout": null, "bookmarksPanel": false, "media": "caller value"}),
    ] {
        let mut direct = given.clone();
        direct["path"] = json!("/tmp/interactive-direct-null-options.pdf");
        app.run("app.exportInteractivePdf", direct).unwrap();
        let direct = sent(&app);
        app.run("app.exportInteractivePdf", given.clone()).unwrap();
        let draft = app.ui.dialog.as_ref().unwrap();
        assert_eq!((draft.s("view"), draft.s("pageLayout")), ("default".into(), "default".into()));
        let exports = app.session.journal.iter().filter(|c| c.0 == "file.exportPdf").count();
        confirm(&mut app).unwrap();
        app.settle_dialogs();
        assert_eq!(app.session.journal.iter().filter(|c| c.0 == "file.exportPdf").count(), exports + 1);
        let through_dialog = sent(&app);
        for key in ["view", "pageLayout", "bookmarksPanel", "media"] {
            assert_eq!(through_dialog.get(key), direct.get(key), "{given}: {key}");
        }
        assert!(app.ui.dialog.is_none());
    }
}

#[test]
fn interactive_pdf_export_keeps_seeded_page_positions_distinct_from_range_text() {
    let mut app = super::table_layout_kit::app(3, false);
    for bad in [json!(-3), json!([1, -3]), json!(0), json!([0]), json!(1.5), json!([1.5]), json!(["-3"]), json!([null])] {
        assert!(app.run("app.exportInteractivePdf", json!({"pages": bad})).unwrap_err().contains("bad page"), "{bad}");
        assert!(app.ui.dialog.is_none(), "{bad}: no export dialog");
    }
    app.run("layout.section", json!({"page": 2, "startNumber": 1})).unwrap();
    app.services.write = Some(Box::new(|_, _| Ok(())));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/interactive-page-positions.pdf".into())));
    for (pages, shown) in [(json!(1), "+1"), (json!([3, 1, 3]), "+3,+1,+3"), (json!("-1"), "-1")] {
        app.run("app.exportInteractivePdf", json!({"pages": pages, "pageNumbering": "section"})).unwrap();
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("pages"), shown);
        confirm(&mut app).unwrap();
        app.settle_dialogs();
        let sent = &app.session.journal.iter().rev().find(|c| c.0 == "file.exportPdf").unwrap().1;
        assert_eq!(sent["pages"], pages, "the selection keeps its original type and order");
    }
    app.run("app.exportInteractivePdf", json!({"pages": [3]})).unwrap();
    app.run("layout.pages.delete", json!({"pages": [2]})).unwrap();
    assert!(confirm(&mut app).unwrap_err().contains("bad page 3"), "OK checks the current page count");
    ctl(&mut app, "ui.dialog.set", json!({"field": "pages", "value": -1}));
    assert!(confirm(&mut app).unwrap_err().contains("bad page -1"), "numeric draft values aren't range text either");
    ctl(&mut app, "ui.dialog.set", json!({"field": "pages", "value": "-1"}));
    let draft = app.ui.dialog.as_ref().unwrap();
    assert!(draft.s("status").is_empty(), "control-channel edits also clear a refusal");
    assert!(!draft.announce_status);
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert!(app.ui.dialog.is_none());
}

#[test]
fn interactive_pdf_export_announces_refusals_and_clears_them_on_form_edits() {
    use super::table_layout_kit as kit;
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = kit::app(1, false);
    kit::open(&mut app, "app.exportInteractivePdf");
    let mut h = kit::harness(app);
    let disabled = |h: &egui_kittest::Harness<'_, DesignApp>, name| h.get_by_role_and_label(Role::TextInput, name).accesskit_node().is_disabled();
    let pages = "Range: Page Numbers";
    assert!(disabled(&h, pages));
    assert!(disabled(&h, "seconds"));
    kit::click(&mut h, &[Role::RadioButton], "Range:", 0);
    assert!(!disabled(&h, pages));
    let status = confirm(h.state_mut()).unwrap_err();
    assert!(status.contains("no pages selected"));
    kit::steps(&mut h, 1);
    assert_eq!(kit::draft(&h).s("status"), status);
    assert!(craft_ui::runtime::frame::take_output(&h.ctx).announcements.contains(&status));
    kit::type_into(&mut h, pages, 0, "1");
    assert!(kit::draft(&h).s("status").is_empty());
    kit::type_into(&mut h, pages, 0, "bad");
    kit::click(&mut h, &[Role::Button], "OK", 0);
    assert!(kit::draft(&h).s("status").contains("does not exist"));
    kit::click(&mut h, &[Role::RadioButton], "All", 0);
    assert!(disabled(&h, pages));
    assert!(kit::draft(&h).s("status").is_empty());
    kit::click(&mut h, &[Role::CheckBox], "Flip Pages Every:", 0);
    assert!(!disabled(&h, "seconds"));
    kit::type_into(&mut h, "seconds", 0, "0");
    kit::click(&mut h, &[Role::Button], "OK", 0);
    assert!(kit::draft(&h).s("status").contains("Flip Pages Every"));
    kit::click(&mut h, &[Role::CheckBox], "Flip Pages Every:", 0);
    assert!(disabled(&h, "seconds"));
    assert!(kit::draft(&h).s("status").is_empty());
}

/// A page range the export would refuse keeps Export to Interactive PDF open, saying why: a
/// browser runs the export before the dialog returns, so a closed dialog would say nothing at all.
#[test]
fn interactive_pdf_export_refuses_a_bad_page_range() {
    let mut app = test_app();
    app.run("app.exportInteractivePdf", json!({"pages": "1-x"})).unwrap();
    assert!(confirm(&mut app).is_err());
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.id, INTERACTIVE_PDF_EXPORT);
    assert_eq!(d.s("status"), "page `x` does not exist");
    // A page the document does not have is refused the same way.
    app.ui.dialog.as_mut().unwrap().fields.insert("pages".into(), json!("9"));
    assert!(confirm(&mut app).is_err());
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "page 9 does not exist");
    // A range the export accepts goes on to ask where to save.
    app.ui.dialog.as_mut().unwrap().fields.insert("pages".into(), json!("1"));
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
}

/// A range of only commas parses to no page at all (not to an error), which the export refuses
/// (`NoPages`). The dialog must refuse it too, rather than close with nothing written and no
/// explanation; a range with the same stray commas around a page still exports that page.
#[test]
fn interactive_pdf_export_refuses_a_range_that_selects_no_page() {
    let mut app = test_app();
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("range".into(), json!("range"));
    app.ui.dialog.as_mut().unwrap().fields.insert("pages".into(), json!(","));
    assert!(confirm(&mut app).is_err());
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.id, INTERACTIVE_PDF_EXPORT);
    assert_eq!(d.s("status"), "nothing to export (no pages selected)");
    app.ui.dialog.as_mut().unwrap().fields.insert("pages".into(), json!(",1,"));
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
}

/// The control channel runs the command with another dialog open: that dialog's live preview leaves
/// the page with it, so Cancel leaves nothing behind and the next edit records its undo step.
#[test]
fn interactive_pdf_export_ends_the_preview_of_the_dialog_it_replaces() {
    let mut app = test_app();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "Hello"})).unwrap()["id"].clone();
    app.run("selection.set", json!({"ids": [frame]})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    let history = app.session.doc().unwrap().history.undo.len();
    let mut d = Dialog::new("textFrameOptions", json!({}));
    seed_text_frame_options(&app, &mut d);
    d.fields.insert("columns".into(), json!("3"));
    d.fields.insert("preview".into(), json!(true));
    text_frame_preview(&mut app, &mut d);
    assert_ne!(app.session.doc().unwrap().doc, before, "the preview shows on the page");
    app.ui.dialog = Some(d);

    let response = ctl(&mut app, "engine.execute", json!({"command": "app.exportInteractivePdf"}));
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(app.ui.dialog.as_ref().unwrap().id, INTERACTIVE_PDF_EXPORT);
    cancel(&mut app);
    let st = app.session.doc().unwrap();
    assert_eq!(st.doc, before);
    assert!(st.interaction.is_none());
    assert_eq!(st.history.undo.len(), history);
    app.run("object.textFrameOptions", json!({"ids": [frame], "columns": 2})).unwrap();
    assert_eq!(app.session.doc().unwrap().history.undo.len(), history + 1);
}

/// With `useDocumentSettings`, an unchanged OK exports the document's stored Spreads and Full Screen
/// as the command with a path does. What the command gives, null included, wins over them, and so
/// does an edit on the dialog.
#[test]
fn interactive_pdf_export_starts_from_the_documents_stored_spreads_and_full_screen() {
    use std::sync::{Arc, Mutex};
    let mut app = super::table_layout_kit::app(4, true);
    let stored = json!({"spreads": true, "fullScreen": true});
    app.run("document.outputSettings", json!({"kind": "pdfExport", "settings": stored})).unwrap();
    let written: Arc<Mutex<Vec<u8>>> = Arc::default();
    let sink = written.clone();
    app.services.write = Some(Box::new(move |_: &str, bytes: &[u8]| {
        *sink.lock().unwrap() = bytes.to_vec();
        Ok(())
    }));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/interactive-stored-settings.pdf".into())));
    // The PDF pages written, and whether the file opens in Full Screen mode.
    let shape = |app: &mut DesignApp| {
        app.settle_dialogs();
        let pdf = std::mem::take(&mut *written.lock().unwrap());
        (designcraft_render::pdf_page_count(&pdf), String::from_utf8_lossy(&pdf).contains("/PageMode/FullScreen"))
    };
    let direct = |app: &mut DesignApp, given: &Value| {
        let mut with_path = given.clone();
        with_path["path"] = json!("/tmp/interactive-stored-direct.pdf");
        app.run("app.exportInteractivePdf", with_path).unwrap();
        shape(app)
    };
    for (given, expected) in [
        (json!({"useDocumentSettings": true}), (Some(3), true)),
        (json!({"useDocumentSettings": true, "spreads": false}), (Some(4), true)),
        (json!({"useDocumentSettings": true, "fullScreen": false}), (Some(3), false)),
        (json!({"useDocumentSettings": true, "spreads": null, "fullScreen": null}), (Some(4), false)),
        (json!({"useDocumentSettings": false}), (Some(4), false)),
        (json!({}), (Some(4), false)),
    ] {
        assert_eq!(direct(&mut app, &given), expected, "{given}: with a path");
        app.run("app.exportInteractivePdf", given.clone()).unwrap();
        confirm(&mut app).unwrap();
        assert_eq!(shape(&mut app), expected, "{given}: through the dialog");
        // `ui.dialog.open` with the same command options starts the same way.
        let response = ctl(&mut app, "ui.dialog.open", json!({"id": INTERACTIVE_PDF_EXPORT, "fields": {"base": given}}));
        assert_eq!(response["ok"], true, "{response}");
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!((d.b("spreads"), d.b("fullScreen")), (expected.0 == Some(3), expected.1), "{given}: ui.dialog.open");
        cancel(&mut app);
    }
    app.run("app.exportInteractivePdf", json!({"useDocumentSettings": true})).unwrap();
    for field in ["spreads", "fullScreen"] {
        ctl(&mut app, "ui.dialog.set", json!({"field": field, "value": false}));
    }
    confirm(&mut app).unwrap();
    assert_eq!(shape(&mut app), (Some(4), false), "edits on the dialog win");
}

/// `{"pages": []}` selects no page. The direct export refuses it (`NoPages`); the dialog must not
/// turn the empty list into an empty range, which would export every page.
#[test]
fn interactive_pdf_export_refuses_an_empty_page_selection() {
    let mut app = test_app();
    let e = app.run("app.exportInteractivePdf", json!({"pages": []})).unwrap_err();
    assert_eq!(e, "nothing to export (no pages selected)");
    assert!(app.ui.dialog.is_none(), "no dialog to confirm");
}

/// The options belong to the document the dialog opened in: OK exports that one, and says so when
/// it has closed instead of exporting another document with its page range and layout.
#[test]
fn interactive_pdf_export_options_are_for_the_document_they_opened_in() {
    let mut app = test_app();
    let first = app.session.active().unwrap().uid;
    app.run("app.exportInteractivePdf", json!({"pages": "2", "advanceSeconds": 0})).unwrap();
    app.run("file.new", json!({"title": "second", "pages": 2})).unwrap();
    let second = app.session.active().unwrap().uid;
    assert_ne!(second, first);
    assert!(confirm(&mut app).unwrap_err().contains("page 2 does not exist"), "the first document supplies the page count");
    assert_eq!(app.session.active().unwrap().uid, second, "a refused range leaves the active document alone");
    ctl(&mut app, "ui.dialog.set", json!({"field": "pages", "value": "1"}));
    assert!(confirm(&mut app).unwrap_err().contains("Flip Pages Every"));
    assert_eq!(app.session.active().unwrap().uid, second, "a refused flip time also leaves it alone");
    ctl(&mut app, "ui.dialog.set", json!({"field": "flip", "value": false}));
    confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().uid, first, "OK exports the document the dialog opened in");
    app.run("app.exportInteractivePdf", json!({})).unwrap();
    app.run("file.close", json!({"index": 0})).unwrap();
    confirm(&mut app).unwrap();
    assert!(app.ui.dialog.is_none());
    assert!(app.ui.status.contains("has closed"), "{}", app.ui.status);
}

/// `bookmarksPanel` and `media` edited on the open dialog (`ui.dialog.set`) reach the export, over the
/// command's value, null included; a flag never edited keeps the command's value.
#[test]
fn interactive_pdf_export_takes_bookmarks_and_media_edited_on_the_dialog() {
    let mut app = test_app();
    app.services.write = Some(Box::new(|_, _| Ok(())));
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some("/tmp/interactive-set-flags.pdf".into())));
    let sent = |app: &crate::DesignApp| app.session.journal.iter().rev().find(|c| c.0 == "file.exportPdf").unwrap().1.clone();
    for key in ["bookmarksPanel", "media"] {
        let other = if key == "media" { "bookmarksPanel" } else { "media" };
        app.run("app.exportInteractivePdf", json!({})).unwrap();
        ctl(&mut app, "ui.dialog.set", json!({"field": key, "value": false}));
        confirm(&mut app).unwrap();
        app.settle_dialogs();
        let params = sent(&app);
        assert_eq!((params[key].clone(), params[other].clone()), (json!(false), json!(true)), "{key} set to false");

        app.run("app.exportInteractivePdf", json!({key: false, other: null})).unwrap();
        ctl(&mut app, "ui.dialog.set", json!({"field": key, "value": true}));
        confirm(&mut app).unwrap();
        app.settle_dialogs();
        let params = sent(&app);
        assert_eq!(
            (params[key].clone(), params[other].clone()),
            (json!(true), Value::Null),
            "{key} set to true over the command's false; the other keeps null"
        );
    }
}

/// Opening Export to Interactive PDF by id binds it to the document it opened in, as the menu item does.
#[test]
fn interactive_pdf_export_opened_by_id_is_for_the_document_it_opened_in() {
    let mut app = test_app();
    let first = app.session.active().unwrap().uid;
    ctl(&mut app, "ui.dialog.open", json!({"id": INTERACTIVE_PDF_EXPORT, "fields": {"range": "range", "pages": "2"}}));
    app.run("file.new", json!({"title": "second", "pages": 1})).unwrap();
    let second = app.session.active().unwrap().uid;
    assert_ne!(second, first);
    assert!(confirm(&mut app).unwrap_err().contains("page 2 does not exist"), "the first document supplies the page count");
    ctl(&mut app, "ui.dialog.set", json!({"field": "pages", "value": "1"}));
    confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().uid, first, "OK exports the document the dialog opened in");
}

/// A refusal that comes from the command's `pageNumbering` goes when that setting is replaced.
#[test]
fn interactive_pdf_export_clears_a_refusal_when_the_base_options_are_replaced() {
    let mut app = test_app();
    app.run("app.exportInteractivePdf", json!({"pageNumbering": "sideways"})).unwrap();
    assert!(confirm(&mut app).unwrap_err().contains("pageNumbering"));
    assert!(!app.ui.dialog.as_ref().unwrap().s("status").is_empty());
    ctl(&mut app, "ui.dialog.set", json!({"field": "base", "value": {"pageNumbering": "section"}}));
    assert!(app.ui.dialog.as_ref().unwrap().s("status").is_empty());
}

/// A rule as the dialog shows it: `current[which]` (the resolved rule, inherited values included)
/// with the fields edited in the dialog (`{prefix}{which}.{field}`) on top.
fn shown_rule(d: &Dialog, prefix: &str, which: &str, current: &Value) -> Value {
    let mut r = match current.get(which) {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let edited = format!("{prefix}{which}.");
    for (k, v) in &d.fields {
        if let Some(field) = k.strip_prefix(&edited) {
            r.insert(field.into(), v.clone());
        }
    }
    Value::Object(r)
}

/// The Document Setup dialog's payload carries the binding, and `layout.documentSetup` binds the document right to
/// left from it: the field's path is good, so a failure in the toggles' test is in the control, not the command.
#[test]
fn document_setup_sends_the_binding_it_holds() {
    let mut app = document_setup_app("points");
    crate::menus::activate(&mut app, "layout.documentSetup", &Value::Null);
    app.ui.dialog.as_mut().unwrap().fields.insert("binding".into(), json!("rightToLeft"));
    let sent = crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(sent["binding"].as_str(), Some("rightToLeft"), "payload: {sent}");
    assert!(app.session.active().unwrap().doc.settings.right_to_left_binding, "the document takes it");
}

/// The number fields of Insert Table and of Paragraph Style Options' sections are named from the
/// captions beside them, not from their internal keys; each name listed is found exactly once.
#[test]
fn dialog_number_fields_are_named_from_their_captions() {
    use super::table_layout_kit as kit;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let para = |section: &str, extra: Value| {
        let mut fields = json!({"name": designcraft_doc::story::BASIC_PARAGRAPH, "section": section});
        if let (Some(f), Value::Object(extra)) = (fields.as_object_mut(), extra) {
            f.extend(extra);
        }
        Dialog::new("paragraphStyleOptions", fields)
    };
    let cases: Vec<(Dialog, &[&str])> = vec![
        (Dialog::new("insertTable", Value::Null), &["Body Rows:", "Columns:", "Header Rows:", "Footer Rows:"]),
        (para("chars", json!({})), &["Size:", "Leading:", "Tracking:"]),
        (para("advanced", json!({})), &["Horizontal Scale:", "Vertical Scale:", "Baseline Shift:", "Skew:"]),
        (para("indents", json!({})), &["Left Indent:", "First Line Indent:", "Right Indent:", "Space Before:", "Space After:"]),
        (para("tabs", json!({})), &["X:"]),
        (para("rules", json!({})), &["Weight:", "Tint:", "Gap Tint:", "Offset:", "Left Indent:", "Right Indent:"]),
        (para("border", json!({})), &["Tint:", "Gap Tint:", "Top Left Corner", "Bottom Right Corner"]),
        (para("shading", json!({})), &["Tint:", "Top Left Corner"]),
        (para("keep", json!({})), &["Keep with Next:", "Start:", "End:"]),
        (para("hyph", json!({})), &["Words with at Least:", "After First:", "Before Last:", "Hyphen Limit:", "Hyphenation Zone:"]),
        (para("justify", json!({})), &["Auto Leading:"]),
        (para("nested", json!({})), &["Lines:", "Characters:"]),
        (
            para("bullets", json!({"p.listType": "numbers", "p.startAt": 1, "p.listTab": 18})),
            &["Level:", "Start At", "Left Indent:", "First Line Indent:", "Tab Position:"],
        ),
        (para("color", json!({})), &["Tint:", "Weight:"]),
        (para("underline", json!({})), &["Weight:", "Offset:", "Tint:"]),
    ];
    for (dialog, names) in cases {
        let what = format!("{} {}", dialog.id, dialog.s("section"));
        let mut app = kit::app(1, false);
        app.ui.dialog = Some(dialog);
        let h = kit::harness_sized(app, egui::vec2(1400.0, 1000.0));
        for name in names {
            let count = h.query_all_by_role_and_label(Role::SpinButton, name).count() + h.query_all_by_role_and_label(Role::TextInput, name).count();
            assert_eq!(count, 1, "{what}: the {name} field");
        }
    }
}

/// In a Chinese interface the number fields are named from the Chinese captions beside them.
#[test]
fn dialog_number_fields_are_named_from_translated_captions() {
    use super::table_layout_kit as kit;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let cases: [(&str, &[&str]); 2] = [("chars", &["Size:", "Leading:", "Tracking:"]), ("advanced", &["Baseline Shift:", "Skew:"])];
    for (section, captions) in cases {
        let mut app = kit::app(1, false);
        app.ui.language = "zh".into();
        app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": designcraft_doc::story::BASIC_PARAGRAPH, "section": section})));
        let h = kit::harness_sized(app, egui::vec2(1400.0, 1000.0));
        for caption in captions {
            let name = crate::i18n::tr("zh", caption);
            assert_eq!(h.query_all_by_role_and_label(Role::SpinButton, name).count(), 1, "{section}: the {name} field");
        }
    }
}

#[test]
fn imported_book_preference_does_not_select_entire_book_in_the_dialog() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.newSample", json!({})).unwrap();
    app.run("toc.generate", json!({"styles":["Headline"]})).unwrap();
    app.session
        .edit(|d, _| {
            d.tocs[0].idml_include_book_documents = Some(true);
            Ok(())
        })
        .unwrap();
    open_toc(&mut app);
    let dialog = app.ui.dialog.as_ref().unwrap();
    assert_eq!(dialog.s("scope"), "currentDocument");
    assert!(!dialog.b("bookAvailable"));
    assert_eq!(toc_params(&app, dialog)["scope"], "currentDocument");
    confirm(&mut app).unwrap();
    let toc = &app.session.doc().unwrap().doc.tocs[0];
    assert_eq!(toc.scope, designcraft_doc::TocScope::CurrentDocument);
    assert_eq!(toc.idml_include_book_documents, Some(true));
}

/// The booklet paper's orientation starts as the printer spread's (two tall pages stay portrait) and
/// follows the Space Between Pages until the user picks one, unless the dialog was opened with one.
#[test]
fn print_booklet_orientation_starts_as_the_printer_spreads() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 300, "pages": 4})).unwrap();
    let a4 = |app: &mut DesignApp, p: Value| {
        open_print_booklet(app, &p).unwrap();
        setup_fields(app, json!({"paper": "A4"}));
        print_booklet_params(app.ui.dialog.as_ref().unwrap()).unwrap()["orientation"].clone()
    };
    assert_eq!(a4(&mut app, json!({})), Value::Null, "the default orientation is the engine's");
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("orientation"), "portrait", "a 200 x 300 pt spread is portrait");
    assert_eq!(a4(&mut app, json!({"orientation": "landscape"})), json!("landscape"), "a chosen orientation stays");
    // A wider gap makes the spread landscape: the default follows it, a picked orientation doesn't.
    open_print_booklet(&mut app, &json!({})).unwrap();
    setup_fields(&mut app, json!({"paper": "A4", "type": "twoUpConsecutive", "spaceBetween": "150 pt"}));
    let mut d = app.ui.dialog.take().unwrap();
    sync_booklet_orientation(&app, &mut d);
    assert_eq!(d.s("orientation"), "landscape");
    assert_eq!(print_booklet_params(&d).unwrap().get("orientation"), None);
    assert_eq!(print_booklet_params(&d).unwrap()["spaceBetween"], json!(150.0));
    d.fields.insert("orientation".into(), json!("portrait"));
    d.fields.insert("spaceBetween".into(), json!("0 pt"));
    sync_booklet_orientation(&app, &mut d);
    assert_eq!(print_booklet_params(&d).unwrap()["orientation"], json!("portrait"));
}

/// Print Booklet's OK refuses a paper, type or orientation it doesn't offer, in the dialog; a preset
/// in another case is the offered one.
#[test]
fn print_booklet_params_refuse_what_the_dialog_does_not_offer() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4})).unwrap();
    for fields in
        [json!({"paper": "Foo"}), json!({"paper": [500, 400]}), json!({"type": "perfectBound"}), json!({"paper": "A4", "orientation": "sideways"})]
    {
        app.ui.dialog = Some(print_booklet_dialog(&mut app, fields.clone()));
        assert!(confirm(&mut app).is_err(), "{fields}");
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert!(!d.s("status").is_empty() && d.announce_status, "{fields}");
    }
    app.ui.dialog = Some(print_booklet_dialog(&mut app, json!({"paper": "a4", "orientation": "portrait"})));
    assert_eq!(print_booklet_params(app.ui.dialog.as_ref().unwrap()).unwrap()["paper"], json!("A4"));
}

/// Print Booklet opened by a script: a bare number is in the ruler unit, as typed text is; a spaceBetween that
/// is no measure is refused; with no document there is no dialog.
#[test]
fn print_booklet_opened_by_a_script_reads_numbers_in_the_ruler_unit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert_eq!(open_print_booklet(&mut app, &json!({})).unwrap_err(), "no document");
    assert!(app.ui.dialog.is_none());
    app.run("file.new", json!({"pages": 4})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "millimeters"})).unwrap();
    app.ui.dialog =
        Some(print_booklet_dialog(&mut app, json!({"paper": "custom", "paperWidth": 210, "paperHeight": "297", "orientation": "portrait"})));
    let p = print_booklet_params(app.ui.dialog.as_ref().unwrap()).unwrap();
    let (w, h) = (p["paper"][0].as_f64().unwrap(), p["paper"][1].as_f64().unwrap());
    assert!((w - 595.3).abs() < 0.5 && (h - 841.9).abs() < 0.5, "an A4 sheet in points: {w} x {h}");
    open_print_booklet(&mut app, &json!({"spaceBetween": "10 mm"})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("spaceBetween"), "10 mm");
    open_print_booklet(&mut app, &json!({"type": "twoUpConsecutive", "spaceBetween": "20000 pt"})).unwrap();
    assert!(print_booklet_params(app.ui.dialog.as_ref().unwrap()).is_err(), "a gap past the engine's cap is refused before the save dialog");
    for gap in [json!(true), json!([1]), json!({})] {
        let e = open_print_booklet(&mut app, &json!({"spaceBetween": gap})).unwrap_err();
        assert!(e.contains("spaceBetween"), "{gap}: {e}");
    }
}

/// A `paper`, `type` or `orientation` the dialog can't show is refused, not dropped for its default.
#[test]
fn print_booklet_dialog_refuses_a_malformed_paper() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4})).unwrap();
    for paper in [json!([500]), json!(true), json!(["a", "b"])] {
        let e = app.run("app.printBooklet", json!({"path": null, "paper": paper})).unwrap_err();
        assert!(e.contains("paper") && app.ui.dialog.is_none(), "{paper}: {e}");
    }
    for bad in [json!({"type": false}), json!({"type": "perfectBound"}), json!({"orientation": 1}), json!({"orientation": "sideways"})] {
        let key = bad.as_object().unwrap().keys().next().unwrap().clone();
        let mut p = bad.clone();
        p["path"] = Value::Null;
        let e = app.run("app.printBooklet", p).unwrap_err();
        assert!(e.contains(&key) && app.ui.dialog.is_none(), "{bad}: {e}");
    }
    for bad in [json!({"paper": "Foolscap"}), json!({"spaceBetween": "wide"}), json!({"path": 42}), json!({"copies": 2}), json!({"colour": true})] {
        let key = bad.as_object().unwrap().keys().next().unwrap().clone();
        let e = app.run("app.printBooklet", bad.clone()).unwrap_err();
        assert!(e.contains(&key) && app.ui.dialog.is_none(), "{bad}: {e}");
    }
    let e = app.run("app.printBooklet", json!({"path": "/tmp/zz.pdf", "print": true, "dryRun": true})).unwrap_err();
    assert!(e.contains("can't be combined"), "{e}");
    app.run("app.printBooklet", json!({"print": true, "dryRun": true, "printer": "Office", "colorMode": "gray"})).unwrap();
    app.run("app.printBooklet", json!({"path": null, "type": "twoUp", "orientation": null})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("type"), "twoUpConsecutive");
    app.run("app.printBooklet", json!({"path": null, "paper": [500, 400]})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("paper"), "custom");
}

/// A page-size preset `file.printBooklet` takes but the picker doesn't offer (A6, Letter - Half) opens as a
/// Custom size of that preset, which OK sends.
#[test]
fn print_booklet_opened_with_another_preset_is_a_custom_size() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4})).unwrap();
    app.run("app.printBooklet", json!({"path": null, "paper": "letter - half", "orientation": "portrait"})).unwrap();
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("paper"), "custom");
    let p = print_booklet_params(d).unwrap();
    assert_eq!((p["paper"][0].as_f64(), p["paper"][1].as_f64()), (Some(396.0), Some(612.0)));
    app.run("app.printBooklet", json!({"path": null, "paper": "A6"})).unwrap();
    let p = print_booklet_params(app.ui.dialog.as_ref().unwrap()).unwrap();
    let (w, h) = (p["paper"][0].as_f64().unwrap(), p["paper"][1].as_f64().unwrap());
    assert!((w - 298.1).abs() < 0.5 && (h - 419.5).abs() < 0.5, "an A6 sheet in points: {w} x {h}");
}

/// Opening Print Booklet over a Style Options dialog with a preview ends the preview, as that dialog's Cancel does.
#[test]
fn print_booklet_replacing_a_style_preview_restores_the_document() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4})).unwrap();
    let before = app.session.doc().unwrap().doc.clone();
    app.session.begin_interaction("Style Options").unwrap();
    app.session.preview("style.paragraph.edit", json!({"name": designcraft_doc::BASIC_PARAGRAPH, "chars": {"size": 24}})).unwrap();
    let mut d = Dialog::new(
        "paragraphStyleOptions",
        json!({"name": designcraft_doc::BASIC_PARAGRAPH, "preview": true, "_previewed": {"chars": {"size": 24}}}),
    );
    record_preview_owner(&app, &mut d);
    app.ui.dialog = Some(d);
    assert_ne!(app.session.doc().unwrap().doc, before);
    app.run("app.printBooklet", json!({"path": null})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("printBooklet"));
    assert_eq!(app.session.doc().unwrap().doc, before);
    assert!(app.session.doc().unwrap().interaction.is_none());
}

/// Bare numbers in Print Booklet's measures are in the document's ruler unit; a unit typed with
/// one stays.
#[test]
fn print_booklet_measures_read_in_the_ruler_unit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": "millimeters"})).unwrap();
    open_print_booklet(&mut app, &json!({})).unwrap();
    setup_fields(
        &mut app,
        json!({"paper": "custom", "paperWidth": "210", "paperHeight": "297 mm", "orientation": "portrait", "type": "twoUpConsecutive", "spaceBetween": "10"}),
    );
    let p = print_booklet_params(app.ui.dialog.as_ref().unwrap()).unwrap();
    let (w, h, gap) = (p["paper"][0].as_f64().unwrap(), p["paper"][1].as_f64().unwrap(), p["spaceBetween"].as_f64().unwrap());
    assert!((w - 595.3).abs() < 0.5 && (h - 841.9).abs() < 0.5, "an A4 sheet in points: {w} x {h}");
    assert!((gap - 28.35).abs() < 0.1, "10 mm between pages: {gap}");
    setup_fields(&mut app, json!({"spaceBetween": ""}));
    assert_eq!(print_booklet_params(app.ui.dialog.as_ref().unwrap()).unwrap()["spaceBetween"], json!(0.0));
}

/// Print Booklet's refusals keep the dialog open and are announced.
#[test]
fn print_booklet_refusals_are_announced() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4})).unwrap();
    for fields in [json!({"type": "twoUpConsecutive", "spaceBetween": "abc"}), json!({"paper": "custom", "paperWidth": "", "paperHeight": "300"})] {
        open_print_booklet(&mut app, &json!({})).unwrap();
        setup_fields(&mut app, fields.clone());
        assert!(confirm(&mut app).is_err(), "{fields}");
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert!(!d.s("status").is_empty() && d.announce_status, "{fields}");
    }
}

/// Guards Table Options' OK: edits on two pages make one `table.options` that holds only the options edited.
#[test]
fn table_options_ok_sends_one_call_with_only_the_changed_keys() {
    use super::table_layout_kit as kit;
    let mut app = kit::app(1, false);
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    app.run("table.insert", json!({"rows": 4, "cols": 3, "headerRows": 1})).unwrap();
    open_table_options(&mut app, &json!({"section": "headers"})).unwrap();
    let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
    kit::steps(&mut h, 3);
    let before = kit::journal(&h, "table.options").len();
    kit::pick(&mut h, "Repeat Header", "Once per Frame");
    kit::steps(&mut h, 2);
    kit::click_first(&mut h, "Table Setup");
    kit::steps(&mut h, 3);
    kit::pick(&mut h, "Draw", "Row Strokes in Front");
    kit::steps(&mut h, 2);
    assert_eq!(kit::journal(&h, "table.options").len(), before, "the pages only edit the draft");
    kit::click(&mut h, &[egui::accesskit::Role::Button], "OK", 0);
    assert!(h.state().ui.dialog.is_none());
    let calls = kit::journal(&h, "table.options");
    assert_eq!(calls.len(), before + 1, "one OK is one table.options");
    let params = calls.last().map(|(_, p)| p.clone()).unwrap_or_default();
    let mut keys: Vec<&str> =
        params.as_object().into_iter().flat_map(|p| p.keys().map(String::as_str)).filter(|k| !matches!(*k, "story" | "table")).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["headerBreak", "strokeOrder"], "{params}");
}

/// Guards Table Options' OK with a page that replaces local formatting beside one that keeps it: a border edit and a
/// row stroke pattern over a cell's own bottom edge make one `table.options`, and one undo gives the table back as it
/// was.
#[test]
fn table_options_ok_replacing_local_strokes_beside_a_border_edit_is_one_undo_step() {
    use super::table_layout_kit as kit;
    let mut app = kit::app(1, false);
    app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
    app.run("table.insert", json!({"rows": 4, "cols": 2})).unwrap();
    app.run("table.setCell", json!({"row": 1, "col": 0, "stroke": {"weight": 2, "edges": "bottom"}})).unwrap();
    let table = |app: &DesignApp| {
        let st = app.session.active().unwrap();
        (**st.doc.stories.values().flat_map(|story| story.tables.values()).next().unwrap()).clone()
    };
    let before = table(&app);
    open_table_options(&mut app, &json!({"section": "setup"})).unwrap();
    let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
    kit::steps(&mut h, 3);
    let calls = kit::journal(&h, "table.options").len();
    kit::type_and_commit(&mut h, "Weight", 0, "3");
    kit::steps(&mut h, 2);
    kit::click_first(&mut h, "Row Strokes");
    kit::steps(&mut h, 3);
    kit::pick(&mut h, "Alternating Pattern", "Every Other Row");
    kit::steps(&mut h, 2);
    let undo = kit::undo_steps(&h);
    kit::click(&mut h, &[egui::accesskit::Role::Button], "OK", 0);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(kit::journal(&h, "table.options").len(), calls + 1, "one OK is one table.options");
    let after = table(h.state());
    assert_ne!(after.options, before.options, "OK applied the border and the pattern");
    assert_ne!(after.cell(1, 0).unwrap().strokes, before.cell(1, 0).unwrap().strokes, "the pattern replaced the cell's own edge");
    assert_eq!(kit::undo_steps(&h), undo + 1, "one OK is one undo step");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(table(h.state()) == before, "one undo gives back the options and the cell's own edge");
}

/// The Number field of Insert Rows and Insert Columns takes up to the table's limit on its axis, as the commands do,
/// and keeps a larger typed value below it.
#[test]
fn insert_rows_and_columns_number_fields_go_to_the_table_limits() {
    use designcraft_doc::{MAX_TABLE_COLS, MAX_TABLE_ROWS};
    use table_layout_kit as kit;
    for (rows, limit) in [(true, MAX_TABLE_ROWS), (false, MAX_TABLE_COLS)] {
        let mut app = kit::app(1, false);
        table_document_for_diagonals(&mut app);
        crate::dialogs::open_insert_tracks(&mut app, rows);
        let mut h = kit::harness(app);
        kit::type_and_commit(&mut h, "Number:", 0, &limit.to_string());
        assert_eq!(kit::draft(&h).n("count"), Some(limit as f64), "the limit is accepted (rows: {rows})");
        kit::type_and_commit(&mut h, "Number:", 0, &(limit + 1).to_string());
        assert!(kit::draft(&h).n("count").is_some_and(|n| n <= limit as f64), "one more is not kept (rows: {rows})");
    }
}

/// The saved table id and rows may name another table once the document has changed, so Insert Rows and Sort refuse a
/// draft whose document was edited while they were open.
#[test]
fn insert_rows_and_sort_dialogs_are_refused_after_their_document_is_edited() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let tid = table_document_for_diagonals(&mut app);
    let rows = |app: &DesignApp| app.session.active().unwrap().doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap().rows.len();
    crate::dialogs::open_insert_tracks(&mut app, true);
    app.run("table.insertRowAbove", json!({})).unwrap();
    let before = rows(&app);
    assert!(confirm(&mut app).is_err());
    assert_eq!(rows(&app), before, "a refused Insert Rows adds nothing");
    // A selection change keeps the contents, so Sort still goes through; an edit does not.
    crate::dialogs::table_sort_form::open(&mut app);
    app.run("table.select", json!({"rows": [1, 1], "cols": [0, 0]})).unwrap();
    assert!(confirm(&mut app).is_ok());
    crate::dialogs::table_sort_form::open(&mut app);
    app.run("table.setCell", json!({"row": 1, "col": 0, "text": "edited"})).unwrap();
    assert!(confirm(&mut app).is_err());
    assert!(app.ui.dialog.is_none() && app.ui.status.contains("changed"), "the closed dialog's reason is on the status line: {}", app.ui.status);
}

/// A dialog opened over the control channel reads its lengths as the one the menu opens: text without a unit is in the
/// document's, a number is points.
#[test]
fn lengths_over_the_channel_are_read_as_in_the_menus_dialog() {
    let dialogs: [(&str, fn(&mut DesignApp), &[&str]); 6] = [
        ("pdfExport", open_pdf_export, &["marksOffset", "bleedTop", "slugTop"]),
        ("createGuides", open_create_guides, &["rowGutter", "columnGutter"]),
        ("marginsAndColumns", open_margins_and_columns, &["marginTop", "gutter"]),
        ("documentSetup", open_document_setup, &["width", "marginTop", "bleedTop", "slugTop"]),
        ("adjustLayout", open_adjust_layout, &["width", "marginTop", "bleedTop"]),
        (crate::object_style_dialog::ID, crate::object_style_dialog::open_new, &["gutter"]),
    ];
    let mut wrong = Vec::new();
    for unit in ["inches", "points", "millimeters"] {
        for (id, open, keys) in dialogs {
            for value in [json!("2"), json!("6 pt"), json!("0.25 in"), json!(6)] {
                let mut app = table_layout_kit::app(2, true);
                app.run("document.preferences", json!({"horizontalUnits": unit})).unwrap();
                let given: Value = keys.iter().map(|key| ((*key).to_owned(), value.clone())).collect::<Map<_, _>>().into();
                open(&mut app);
                let mut menu = app.ui.dialog.take().unwrap_or_else(|| panic!("the menu opens {id}"));
                menu.fields.extend(given.as_object().cloned().unwrap());
                assert_eq!(ctl(&mut app, "ui.dialog.open", json!({"id": id, "fields": given}))["ok"], true, "{id}");
                let channel = app.ui.dialog.take().unwrap();
                for key in keys {
                    if menu.m(key).is_none() || channel.m(key) != menu.m(key) {
                        wrong.push(format!("{id} {key} {value} in {unit}: {:?}, the menu's {:?}", channel.m(key), menu.m(key)));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Export PDF and the book's export, opened over the control channel, ask for the marks, bleed and slug the menu's would, and
/// for ones the export takes. A side of the slug that isn't given is the document's; a book has several documents, so there each
/// is given.
#[test]
fn an_export_over_the_channel_has_the_marks_bleed_and_slug_of_the_menus() {
    for book in [false, true] {
        let mut app = table_layout_kit::app(2, true);
        app.run("document.preferences", json!({"horizontalUnits": "inches"})).unwrap();
        app.run("layout.documentSetup", json!({"bleed": [9, 9, 9, 9], "slug": [18, 27, 36, 45]})).unwrap();
        let mut given =
            json!({"book": book, "marksCrop": true, "marksOffset": "0.5", "bleed": false, "bleedTop": "0.25", "slug": true, "slugBottom": "1"});
        if book {
            for (side, width) in [("slugTop", "0.5"), ("slugInside", "0.75"), ("slugOutside", "18 pt")] {
                given[side] = json!(width);
            }
            open_book_pdf_export(&mut app)
        } else {
            open_pdf_export(&mut app)
        }
        let mut menu = app.ui.dialog.take().unwrap();
        menu.fields.extend(given.as_object().cloned().unwrap());
        assert_eq!(ctl(&mut app, "ui.dialog.open", json!({"id": "pdfExport", "fields": given}))["ok"], true);
        let channel = app.ui.dialog.take().unwrap();
        let asked = |d: &Dialog| {
            let params = pdf_export_params(d);
            ["marks", "bleed", "slug"].map(|key| params[key].clone())
        };
        assert_eq!(asked(&channel), asked(&menu), "book: {book}");
        assert_eq!([&channel, &menu].map(marks_bleed::check), [None, None], "book: {book}");
        assert!(asked(&channel)[1][0].as_f64().is_some_and(|top| (top - 18.0).abs() < 1e-6), "a quarter of an inch: {:?}", asked(&channel));
    }
}
