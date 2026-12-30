//! The Print dialog, driven as a user drives it.

use super::super::table_layout_kit as kit;
use super::{host::NOTICE, print_params, print_seed, settings::stored_form};
use crate::DesignApp;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

const BUTTON: &[Role] = &[Role::Button];
const CHECK: &[Role] = &[Role::CheckBox];
const RADIO: &[Role] = &[Role::RadioButton];
/// What a row of the section list reports itself as.
const ROW: &[Role] = &[Role::ListItem, Role::ListBoxOption, Role::Row, Role::TreeItem];

/// Shows the section named `label`, as a click on the list does.
fn go(h: &mut egui_kittest::Harness<'_, DesignApp>, label: &str) {
    kit::click(h, ROW, label, 0);
}

/// Whether the picker whose name contains `part` takes no input.
fn picker_disabled(h: &egui_kittest::Harness<'_, DesignApp>, part: &str) -> bool {
    let mut found = h.query_all_by_label_contains(part).filter(|node| node.accesskit_node().role() == Role::ComboBox);
    found.next().unwrap_or_else(|| panic!("no picker named like {part:?}")).accesskit_node().is_disabled()
}

/// Whether a node has `text` in its name or its value, as read-only text reports it.
fn says(h: &egui_kittest::Harness<'_, DesignApp>, text: &str) -> bool {
    let has = |node: &egui_kittest::Node<'_>| {
        let node = node.accesskit_node();
        node.label().is_some_and(|name| name.contains(text)) || node.value().is_some_and(|value| value.contains(text))
    };
    h.query_all(egui_kittest::kittest::By::new()).any(|node| has(&node))
}

/// The print settings stored with the active document.
fn stored(app: &mut DesignApp) -> Value {
    app.session.execute("document.outputSettings", &json!({"kind": "print"})).unwrap()["settings"].clone()
}

/// Regression: Print keeps the printer, copies, page range, sequence, scaling, marks, bleed and output flags in the
/// draft, forwards them to `file.print`, and shows why a print failed.
#[test]
fn print_edits_the_draft_and_shows_a_refusal() {
    let mut app = kit::app(4, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    let _ = h.get_by_role_and_label(Role::Dialog, "Print");
    kit::type_and_commit_named_like(&mut h, "Copies", 0, "2");
    kit::click(&mut h, RADIO, "Range:", 0);
    kit::type_and_commit_named_like(&mut h, "Pages", 0, "1-3");
    kit::pick_named_like(&mut h, "Sequence", 0, "Odd Pages Only");
    kit::click(&mut h, CHECK, "Reverse Order", 0);
    go(&mut h, "Setup");
    kit::pick_named_like(&mut h, "Two-sided", 0, "Short edge");
    kit::pick_named_like(&mut h, "Scaling", 0, "Actual Size");
    go(&mut h, "Marks and Bleed");
    kit::click(&mut h, CHECK, "Include document bleed", 0);
    kit::click(&mut h, CHECK, "Crop Marks", 0);
    kit::click(&mut h, CHECK, "Page Information", 0);
    kit::type_and_commit_named_like(&mut h, "Weight", 0, "0.5 pt");
    kit::type_and_commit_named_like(&mut h, "Offset", 0, "8 pt");
    go(&mut h, "Output");
    kit::pick_named_like(&mut h, "Color", 0, "Composite Gray");
    kit::click(&mut h, CHECK, "Text As Black", 0);
    kit::pick_named_like(&mut h, "Standard", 0, "PDF/X-4");
    go(&mut h, "Graphics");
    kit::click(&mut h, CHECK, "Compress images", 0);
    go(&mut h, "Advanced");
    kit::pick_named_like(&mut h, "Preset", 0, "Medium Resolution");

    let d = kit::draft(&h);
    assert_eq!(
        (d.s("copies"), d.s("range"), d.s("pages"), d.s("sequence"), d.b("reverseOrder"), d.s("scaling")),
        ("2".to_owned(), "range".to_owned(), "1-3".to_owned(), "odd".to_owned(), true, "exact".to_owned())
    );
    assert_eq!(d.s("duplex"), "shortEdge");
    assert_eq!((d.s("colorMode"), d.b("textAsBlack")), ("gray".to_owned(), true));
    assert_eq!(
        (d.b("bleed"), d.b("marksCrop"), d.b("marksBleed"), d.b("marksPageInfo"), d.s("standard"), d.s("flatten"), d.b("compressImages")),
        (true, true, false, true, "x4".to_owned(), "medium".to_owned(), true)
    );

    let params = print_params(d);
    assert_eq!(params["sequence"], "odd");
    assert_eq!(params["reverseOrder"], true);
    assert_eq!(params["scaling"], "exact");
    assert_eq!(params["duplex"], "shortEdge");
    assert_eq!((&params["colorMode"], &params["textAsBlack"]), (&json!("gray"), &json!(true)));
    assert!(params.get("grayscale").is_none(), "one key names the colour mode");
    assert_eq!(params["marks"], json!({"crop": true, "bleed": false, "pageInfo": true, "weight": 0.5, "offset": 8.0}));
    assert_eq!(params["bleed"], true);
    assert_eq!(params["standard"], "x4");
    assert_eq!(params["flatten"], "medium");
    assert_eq!(params["compressImages"], true);

    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dry_params = params;
        dry_params["dryRun"] = json!(true);
        let res = h.state_mut().session.execute("file.print", &dry_params).unwrap();
        assert_eq!(res["pages"], 2, "odd pages in 1-3 are pages 1 and 3");
        assert!(res["bytes"].as_u64().unwrap() > 500);
        let command: Vec<&str> = res["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(
            command.contains(&"fit-to-page=false") || command.contains(&"scaling=exact"),
            "Actual Size scaling must reach craft-print: {command:?}"
        );
        assert!(command.iter().any(|c| c.ends_with("two-sided-short-edge")), "the Two-sided choice must reach craft-print: {command:?}");
    }
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("status".into(), json!("No printer is available"));
    kit::steps(&mut h, 3);
    assert!(says(&h, "Error: No printer is available"));
    kit::click(&mut h, BUTTON, "Cancel", 0);
    assert!(h.state().ui.dialog.is_none());
}

/// Regression: legacy `marks: true` still works on untouched automation drafts, and once shown
/// in the Print dialog it expands into the individual checkboxes so unchecking them sticks.
#[test]
fn print_legacy_marks_normalizes_in_ui_and_keeps_untouched_fallback() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("marks".into(), json!(true));
    assert_eq!(
        print_params(app.ui.dialog.as_ref().unwrap())["marks"],
        json!({"crop": true, "bleed": true, "pageInfo": true, "weight": 0.25, "offset": 6.0})
    );

    let mut h = kit::harness(app);
    let _ = h.get_by_role_and_label(Role::Dialog, "Print");
    let d = kit::draft(&h);
    assert_eq!((d.b("marksCrop"), d.b("marksBleed"), d.b("marksPageInfo"), d.b("marks")), (true, true, true, false));

    go(&mut h, "Marks and Bleed");
    kit::click(&mut h, CHECK, "Crop Marks", 0);
    kit::click(&mut h, CHECK, "Bleed Marks", 0);
    kit::click(&mut h, CHECK, "Page Information", 0);
    let marks = print_params(kit::draft(&h))["marks"].clone();
    assert_eq!(marks["crop"], false);
    assert_eq!(marks["bleed"], false);
    assert_eq!(marks["pageInfo"], false);
}

/// A draft's boolean or number reaches `file.print` as it is, and null or empty choices take the defaults.
#[test]
fn print_params_pass_non_string_choices_through() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("flatten".into(), json!(150));
    d.fields.insert("standard".into(), Value::Null);
    d.fields.insert("sequence".into(), json!(""));
    let params = print_params(app.ui.dialog.as_ref().unwrap());
    assert_eq!((&params["flatten"], &params["standard"], &params["sequence"]), (&json!(150), &json!("none"), &json!("all")));
    app.ui.dialog.as_mut().unwrap().fields.insert("flatten".into(), json!(false));
    assert_eq!(print_params(app.ui.dialog.as_ref().unwrap())["flatten"], json!(false));
}

/// Mark weight or offset text that is no measure keeps the Print dialog open with the reason.
#[test]
fn print_refuses_a_mark_weight_that_is_not_a_measure() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("marksCrop".into(), json!(true));
    d.fields.insert("marksWeight".into(), json!("abc"));
    assert!(crate::dialogs::confirm(&mut app).is_err());
    let d = app.ui.dialog.as_ref().expect("the dialog stays open");
    assert!(!d.s("status").is_empty());
    assert_eq!(d.s("section"), "marksAndBleed", "the section with the refused field shows");
    assert!(stored(&mut app).is_null(), "a refused print keeps nothing");
}

/// Clicks the control named `label` of `role` and collects all live-region announcements emitted during the click
/// and its settle frames.
fn click_announcements(h: &mut egui_kittest::Harness<'_, DesignApp>, role: Role, label: &str) -> Vec<String> {
    let _ = craft_ui::runtime::frame::take_output(&h.ctx);
    let at = h.get_by_role_and_label(role, label).rect().center();
    let mut out = Vec::new();
    kit::event(h, egui::Event::PointerMoved(at));
    out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
    for pressed in [true, false] {
        kit::event(h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    for _ in 0..3 {
        kit::steps(h, 1);
        out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    out
}

/// Regression (#4097): enabling Spreads disables Sequence, resets it to All Pages with a live-region
/// announcement, and reports the printed sheet count rather than the underlying single-page count.
#[test]
fn print_spreads_disables_sequence_and_reports_sheet_count() {
    let mut app = kit::app(4, true);
    crate::dialogs::open_print(&mut app);
    // Even before the first UI pass, print_params keeps spreads consistent with sequence="all".
    {
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("spreads".into(), json!(true));
        d.fields.insert("sequence".into(), json!("odd"));
        assert_eq!(print_params(d)["sequence"], "all");
        d.fields.insert("spreads".into(), json!(false));
        d.fields.insert("sequence".into(), json!("all"));
    }

    let mut h = kit::harness(app);
    let _ = h.get_by_role_and_label(Role::Dialog, "Print");
    assert!(!picker_disabled(&h, "Sequence"));
    kit::pick_named_like(&mut h, "Sequence", 0, "Odd Pages Only");
    assert_eq!(kit::draft(&h).s("sequence"), "odd");

    let announced = click_announcements(&mut h, Role::CheckBox, "Spreads");
    assert_eq!(announced, vec!["Sequence reset to All Pages for spreads".to_owned()], "resetting Sequence away from focus must be announced once");
    kit::steps(&mut h, 1);
    assert!(craft_ui::runtime::frame::take_output(&h.ctx).announcements.is_empty(), "later renders must not re-announce");
    assert!(picker_disabled(&h, "Sequence"), "Sequence must be disabled while Spreads is on");
    assert_eq!(kit::draft(&h).s("sequence"), "all");
    let params = print_params(kit::draft(&h));
    assert_eq!((&params["spreads"], &params["sequence"]), (&json!(true), &json!("all")));

    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dry_params = params;
        dry_params["dryRun"] = json!(true);
        let res = h.state_mut().session.execute("file.print", &dry_params).unwrap();
        assert_eq!(res["pages"], 3, "4 facing pages print as 3 spreads");
    }

    let uncheck_announced = click_announcements(&mut h, Role::CheckBox, "Spreads");
    assert!(uncheck_announced.is_empty(), "unchecking Spreads must not announce a reset");
    assert!(!picker_disabled(&h, "Sequence"), "Sequence is active again when Spreads is off");

    let noop_announced = click_announcements(&mut h, Role::CheckBox, "Spreads");
    assert!(noop_announced.is_empty(), "enabling Spreads when Sequence is already All must not announce a reset");
}

/// The settings a document keeps come back out of the dialog as they went in, whatever they are and in whatever unit the
/// dialog shows lengths: every value of each key, beside a different choice of the others each time.
#[test]
fn stored_settings_survive_the_dialog() {
    let values: &[(&str, &[Value])] = &[
        ("copies", &[json!(1), json!(7), json!(999)]),
        ("collate", &[json!(true), json!(false)]),
        ("duplex", &[json!("default"), json!("off"), json!("longEdge"), json!("shortEdge")]),
        ("scaling", &[json!("shrinkToFit"), json!("exact")]),
        ("colorMode", &[json!("unchanged"), json!("gray"), json!("rgb"), json!("cmyk")]),
        ("textAsBlack", &[json!(false), json!(true)]),
        (
            "colorManagement",
            &[
                json!({"handling": "app"}),
                json!({"handling": "printer"}),
                json!({"handling": "app", "preserveRgb": true}),
                json!({"handling": "app", "preserveRgb": true, "preserveCmyk": true}),
            ],
        ),
        ("sequence", &[json!("all"), json!("odd"), json!("even")]),
        ("reverseOrder", &[json!(false), json!(true)]),
        ("bleed", &[json!(false), json!(true)]),
        (
            "marks",
            &[
                json!(true),
                json!(false),
                json!({"crop": true}),
                json!({"crop": false, "bleed": true, "pageInfo": true, "weight": 0.1, "offset": 7.77}),
                json!({"crop": true, "bleed": false, "pageInfo": false, "weight": 1.0 / 3.0, "offset": 25.4}),
            ],
        ),
        ("standard", &[json!("none"), json!("x1a"), json!("x4")]),
        ("flatten", &[json!(false), json!("high"), json!("low"), json!(150)]),
        ("compressImages", &[json!(false), json!(true)]),
        ("sendData", &[json!("all"), json!("optimized"), json!("proxy"), json!("none")]),
        ("outputResolution", &[json!(72), json!(1200.5)]),
        ("fonts", &[json!("subset"), json!("complete")]),
        ("asBitmap", &[json!(false), json!(true)]),
        ("bitmapResolution", &[json!(150), json!(600)]),
        ("pagesPerJob", &[json!(1), json!(25)]),
        ("compression", &[json!({"color": {"downsample": "bicubic", "ppi": 150}})]),
        ("tagged", &[json!(true)]),
    ];
    // What `file.print` reads `marks` as: a member left out is off, or its default measure.
    let whole = |marks: &Value| {
        let on = marks == &json!(true);
        let member = |key: &str, default: Value| marks.get(key).cloned().unwrap_or(default);
        json!({"crop": member("crop", json!(on)), "bleed": member("bleed", json!(on)), "pageInfo": member("pageInfo", json!(on)),
            "weight": member("weight", json!(0.25)), "offset": member("offset", json!(6.0))})
    };
    for (round, unit) in designcraft_geom::Unit::ALL.into_iter().cycle().take(60).enumerate() {
        let mut given = json!({});
        for (at, (key, choices)) in values.iter().enumerate() {
            // Each key goes through its values at its own pace, and is missing now and then.
            let pick = (round * (at + 1) + round / 7) % (choices.len() + 1);
            if let Some(value) = choices.get(pick) {
                given[*key] = value.clone();
            }
        }
        // Spreads print with every page; the other rounds have a sequence.
        if round % 5 == 0 {
            given["spreads"] = json!(true);
            given["sequence"] = json!("all");
        }
        let mut d = crate::dialogs::Dialog::new("print", json!({}));
        d.unit = unit;
        print_seed(&mut d, &given);
        let back = stored_form(&print_params(&d));
        for (key, value) in given.as_object().unwrap() {
            let expected = if key == "marks" { whole(value) } else { value.clone() };
            assert_eq!(back[key], expected, "`{key}` in {unit:?} of {given}");
        }
        assert_eq!(stored_form(&back), back, "only keys a document keeps");
    }
}

/// Done keeps the settings with the document as one undo step and prints nothing; the dialog opens on them, without the
/// ones chosen per job; saving them again, or cancelling, changes nothing.
#[test]
fn save_keeps_the_settings_and_the_dialog_opens_on_them() {
    let mut app = kit::app(3, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    let before = kit::undo_steps(&h);
    kit::type_and_commit_named_like(&mut h, "Copies", 0, "3");
    kit::click(&mut h, CHECK, "Collate", 0);
    kit::click(&mut h, RADIO, "Range:", 0);
    kit::type_and_commit_named_like(&mut h, "Pages", 0, "2-3");
    assert_eq!(print_params(kit::draft(&h))["pages"], "2-3");
    kit::click(&mut h, BUTTON, "Done", 0);
    assert!(h.state().ui.dialog.is_none(), "Done closes the dialog");
    assert!(kit::journal(&h, "file.print").is_empty(), "nothing is printed");
    let kept = stored(h.state_mut());
    assert_eq!((&kept["copies"], &kept["collate"]), (&json!(3), &json!(false)));
    for per_job in ["pages", "printer", "layouts", "media", "driverOptions", "pageNumbering"] {
        assert!(kept.get(per_job).is_none(), "{per_job} is chosen per job");
    }
    assert_eq!(kit::undo_steps(&h), before + 1);

    crate::dialogs::open_print(h.state_mut());
    kit::steps(&mut h, 3);
    let d = kit::draft(&h);
    assert_eq!((d.s("copies"), d.b("collate"), d.s("range")), ("3".to_owned(), false, "all".to_owned()));
    kit::click(&mut h, BUTTON, "Done", 0);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(kit::undo_steps(&h), before + 1, "the same settings add no step");

    crate::dialogs::open_print(h.state_mut());
    kit::steps(&mut h, 3);
    kit::type_and_commit_named_like(&mut h, "Copies", 0, "9");
    kit::click(&mut h, BUTTON, "Cancel", 0);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(stored(h.state_mut())["copies"], 3, "Cancel keeps the stored settings");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(stored(h.state_mut()).is_null());
}

/// A refusal in the window keeps the dialog open on the section it is about and says why, until something changes; the
/// refused settings are not kept.
#[test]
fn a_refused_print_shows_its_section_until_an_edit() {
    let mut app = kit::app(2, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    go(&mut h, "Marks and Bleed");
    kit::click(&mut h, CHECK, "Crop Marks", 0);
    kit::type_and_commit_named_like(&mut h, "Weight", 0, "abc");
    go(&mut h, "General");
    kit::click(&mut h, BUTTON, "Print", 0);
    kit::steps(&mut h, 2);
    let why = "Enter the mark weight as a measure.";
    assert_eq!(kit::draft(&h).s("section"), "marksAndBleed");
    assert!(kit::shows(&h, "Crop Marks"), "its rows show");
    assert!(says(&h, &format!("Error: {why}")), "color is not the only sign");
    kit::click(&mut h, CHECK, "Crop Marks", 0);
    assert!(!says(&h, why), "an edit takes it away");
    assert!(stored(h.state_mut()).is_null());
}

/// Settings stored by a later version, or edited by hand, don't keep the dialog from opening: what this build takes is
/// used, and the dialog says what it isn't.
#[test]
fn a_stored_value_this_build_refuses_is_left_out() {
    let mut app = kit::app(1, false);
    let settings = json!({"copies": 4, "duplex": "sideways"});
    let settings = designcraft_doc::OutputParams(settings.as_object().unwrap().clone());
    app.session
        .edit(|doc, _| {
            doc.settings.output.set(designcraft_doc::OutputKind::Print, Some(settings));
            Ok(())
        })
        .unwrap();
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("copies"), d.s("duplex")), ("4".to_owned(), "default".to_owned()));
    let said = d.s(NOTICE);
    assert!(said.contains("`duplex` (unknown `duplex` `sideways`"), "the reason alone, without the command's name: {said}");
    let h = kit::harness(app);
    assert!(says(&h, &said) && !says(&h, "Error:"), "it is no refusal");
}

/// The Summary follows the other sections while the dialog is open.
#[test]
fn the_summary_lists_the_draft() {
    let mut app = kit::app(6, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    kit::click(&mut h, RADIO, "Range:", 0);
    kit::type_and_commit_named_like(&mut h, "Pages", 0, "2-4");
    go(&mut h, "Summary");
    assert!(says(&h, "3 (2-4)"));
    go(&mut h, "Marks and Bleed");
    kit::click(&mut h, CHECK, "Crop Marks", 0);
    go(&mut h, "Summary");
    assert!(says(&h, "no bleed"));
}

/// Whether the check box named `label` takes no input.
fn check_disabled(h: &egui_kittest::Harness<'_, DesignApp>, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().is_disabled()
}

/// A printer profile belongs to a composite mode: Color Management says why it takes none, takes one once the mode
/// converts, and the document keeps the mode and its profile together.
#[test]
fn a_printer_profile_goes_with_its_color_mode() {
    let press = designcraft_color::cms::GENERIC_CMYK;
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    go(&mut h, "Color Management");
    assert!(picker_disabled(&h, "Printer Profile"));
    assert!(says(&h, "Pick Composite RGB or Composite CMYK"));

    go(&mut h, "Output");
    kit::pick_named_like(&mut h, "Color", 0, "Composite CMYK");
    go(&mut h, "Color Management");
    assert!(!picker_disabled(&h, "Printer Profile"));
    assert!((check_disabled(&h, "Preserve RGB Numbers"), check_disabled(&h, "Preserve CMYK Numbers")) == (true, false));
    assert!(says(&h, "converted twice"));
    kit::pick_named_like(&mut h, "Printer Profile", 0, press);
    kit::click(&mut h, CHECK, "Preserve CMYK Numbers", 0);
    let management = json!({"handling": "app", "profile": press, "preserveCmyk": true});
    assert_eq!(print_params(kit::draft(&h))["colorManagement"], management);
    kit::click(&mut h, BUTTON, "Done", 0);
    assert_eq!(stored(h.state_mut())["colorManagement"], management);

    crate::dialogs::open_print(h.state_mut());
    kit::steps(&mut h, 3);
    let d = kit::draft(&h);
    assert!(d.s(NOTICE).is_empty(), "every stored colour is used: {}", d.s(NOTICE));
    assert_eq!((d.s("colorMode"), d.s("printerProfile"), d.b("preserveCmyk")), ("cmyk".to_owned(), press.to_owned(), true));

    // With the printer converting, the profile stays in its field but not in the job.
    go(&mut h, "Color Management");
    kit::pick_named_like(&mut h, "Color Handling", 0, "Let Printer Determine Colors");
    assert!(picker_disabled(&h, "Printer Profile") && check_disabled(&h, "Preserve CMYK Numbers"));
    assert!(!says(&h, "converted twice"));
    let d = kit::draft(&h);
    assert_eq!(d.s("printerProfile"), press);
    assert_eq!(print_params(d)["colorManagement"], json!({"handling": "printer"}));
}

/// Settings kept in the older form open as Composite Gray, and a colour mode the PDF standard can't hold keeps the
/// dialog open on Output with the reason.
#[test]
fn old_gray_opens_and_a_ruled_out_mode_is_refused() {
    let mut app = kit::app(1, false);
    app.run("document.outputSettings", json!({"kind": "print", "settings": {"grayscale": true}})).unwrap();
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.s("colorMode"), "gray");
    d.fields.insert("colorMode".into(), json!("rgb"));
    d.fields.insert("standard".into(), json!("x4"));
    d.fields.insert("save".into(), json!(true));
    assert!(crate::dialogs::confirm(&mut app).is_err());
    let d = app.ui.dialog.as_mut().expect("the dialog stays open");
    assert_eq!(d.s("section"), "output");
    assert!(d.s("status").contains("PDF/X"), "{}", d.s("status"));
    d.fields.insert("standard".into(), json!("none"));
    d.fields.insert("save".into(), json!(true));
    crate::dialogs::confirm(&mut app).unwrap();
    let kept = stored(&mut app);
    assert_eq!(kept["colorMode"], "rgb");
    assert!(kept.get("grayscale").is_none(), "stored in the new form: {kept}");
}

/// With alternate layouts, Print each of them unless the ticks say otherwise: the ticks shown are the ones that print.
#[test]
fn every_layout_prints_until_one_is_unticked() {
    let mut app = kit::app(2, false);
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    kit::click(&mut h, RADIO, "Layouts:", 0);
    let all = print_params(kit::draft(&h))["layouts"].clone();
    assert!(all.as_array().is_some_and(|names| names.len() == 2 && names.contains(&json!("Wide"))), "{all}");
    kit::click(&mut h, CHECK, "Wide", 0);
    let left = print_params(kit::draft(&h))["layouts"].clone();
    assert!(left.as_array().is_some_and(|names| names.len() == 1 && !names.contains(&json!("Wide"))), "{left}");
}

/// Settings the dialog has no control for print as they are stored. Page groups can't be combined with collated copies, so
/// those are refused where Collate is, until it is off.
#[test]
fn stored_settings_without_a_control_print() {
    let mut app = kit::app(5, false);
    let stored = json!({"sendData": "optimized", "outputResolution": 300, "pagesPerJob": 2});
    app.run("document.outputSettings", json!({"kind": "print", "settings": stored})).unwrap();
    crate::dialogs::open_print(&mut app);
    let refusal = |app: &DesignApp| super::refusal(app.ui.dialog.as_ref().unwrap()).map(|(section, _)| section.id);
    let params = print_params(app.ui.dialog.as_ref().unwrap());
    assert_eq!((&params["outputResolution"], &params["pagesPerJob"]), (&json!(300), &json!(2)));
    assert_eq!(refusal(&app), None, "one copy has nothing to collate");
    set(&mut app, "copies", json!(2));
    assert_eq!(refusal(&app), Some("general"));
    set(&mut app, "collate", json!(false));
    assert_eq!(refusal(&app), None);
}

/// Collate takes input for several copies only, and the dialog says when that changes.
#[test]
fn collate_is_for_several_copies() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    assert!(check_disabled(&h, "Collate"));
    kit::type_and_commit_named_like(&mut h, "Copies", 0, "2");
    assert!(!check_disabled(&h, "Collate"));
    let said = |before: u32, after: u32| {
        let draft = |copies: u32| crate::dialogs::Dialog::new("print", json!({"copies": copies}));
        (super::section("general").unwrap().announcement)("en", &draft(before), &draft(after))
    };
    assert!(said(1, 2).is_some() && said(2, 1).is_some() && said(2, 3).is_none());
}

/// Where the dialog has a control for a setting, the Summary names the setting as the control does, in the control's section
/// and in the order of the rows.
#[test]
fn the_summary_follows_the_controls() {
    let mut app = kit::app(4, false);
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    let plain = |label: &str| label.trim_end_matches(':').to_owned();
    let mut seen = std::collections::BTreeSet::new();
    for given in [
        json!({"copies": 2, "textAsBlack": true, "asBitmap": true, "media": "A4", "printer": "Office", "range": "layouts", "layouts": ["Wide"], "separateJobs": true}),
        json!({"colorMode": "cmyk", "preserveCmyk": true}),
        json!({"colorMode": "rgb", "preserveRgb": true}),
    ] {
        app.ui.dialog = Some(super::draft(&mut app, given));
        let d = app.ui.dialog.clone().unwrap();
        // Only a CUPS queue takes a paper by its key.
        let mut params = super::job_params(&app, &d);
        if !cfg!(unix) {
            params["media"] = Value::Null;
        }
        let summary = app.session.execute("file.printSummary", &params).unwrap();
        for group in summary["groups"].as_array().unwrap() {
            let Some(section) = super::section(group["id"].as_str().unwrap()) else { continue };
            let rows: Vec<(String, String)> =
                (section.rows)(&mut app, &d).into_iter().map(|row| (row.key.clone(), plain(row.label.as_str()))).collect();
            let mut last = 0;
            for line in group["lines"].as_array().unwrap() {
                let key = line["key"].as_str().unwrap();
                let row = match key {
                    // The row is the field of a group with the setting's name.
                    "flatten" => continue,
                    "pages" => "range",
                    "printerProfile" if d.s("colorMode") == "rgb" => "printerProfileRgb",
                    key => key,
                };
                let at = rows.iter().position(|(key, _)| key == row);
                // Not in this section: then in no other, or it stands in the wrong group.
                let Some(at) = at else {
                    let elsewhere = super::PRINT_SECTIONS
                        .iter()
                        .filter(|other| other.id != "summary")
                        .any(|other| (other.rows)(&mut app, &d).iter().any(|other| other.key == row));
                    assert!(!elsewhere, "`{key}` has its control in another section than {}", section.id);
                    continue;
                };
                assert_eq!(line["label"], rows[at].1, "`{key}`");
                assert!(at >= last, "`{key}` is out of order: {rows:?}");
                last = at;
                seen.insert(key.to_owned());
            }
        }
    }
    for key in [
        "copies",
        "collate",
        "reverseOrder",
        "duplex",
        "scaling",
        "marksCrop",
        "bleed",
        "textAsBlack",
        "fonts",
        "colorHandling",
        "printerProfile",
        "asBitmap",
        "preserveRgb",
    ] {
        assert!(seen.contains(key), "`{key}` was compared: {seen:?}");
    }
}

/// The first Printer Profile of Composite CMYK is the document's, with its name; Composite RGB prints into sRGB and keeps
/// the profile chosen for CMYK out of the job.
#[test]
fn the_printer_profile_names_what_the_mode_prints_into() {
    let mut app = kit::app(1, false);
    let (own, press) = (designcraft_color::cms::COATED_FOGRA39, designcraft_color::cms::GENERIC_CMYK);
    app.session
        .edit(|doc, _| {
            doc.color_profiles.cmyk = Some(designcraft_color::cms::DocProfile { name: own.into(), asset: None });
            Ok(())
        })
        .unwrap();
    app.ui.dialog = Some(super::draft(&mut app, json!({"colorMode": "cmyk", "section": "colorManagement"})));
    let mut h = kit::harness(app);
    assert!(kit::picker_shows(&h, "Printer Profile", &format!("Document CMYK - {own}")));
    kit::pick_named_like(&mut h, "Printer Profile", 0, press);
    set(h.state_mut(), "colorMode", json!("rgb"));
    kit::steps(&mut h, 3);
    assert!(h.query_all_by_label_contains("Printer Profile").all(|node| node.accesskit_node().role() != Role::ComboBox), "one profile, no menu");
    assert!(says(&h, designcraft_color::cms::SRGB));
    assert_eq!(print_params(kit::draft(&h))["colorManagement"], json!({"handling": "app"}));
    set(h.state_mut(), "colorMode", json!("cmyk"));
    kit::steps(&mut h, 3);
    assert_eq!(print_params(kit::draft(&h))["colorManagement"]["profile"], press, "it comes back with the mode");
}

/// A conversion stored for Leave Unchanged gives way to a mode chosen in the dialog, and the document's own CMYK, stored by
/// name, is the default printer profile.
#[test]
fn a_chosen_mode_replaces_a_stored_conversion() {
    let mut app = kit::app(1, false);
    let store = |app: &mut DesignApp, settings: Value| {
        app.run("document.outputSettings", json!({"kind": "print", "settings": settings})).unwrap();
        crate::dialogs::open_print(app);
    };
    store(&mut app, json!({"output": {"conversion": "destination", "destination": designcraft_color::cms::SRGB}}));
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(print_params(d)["output"]["conversion"], "destination", "kept while colors are left unchanged");
    d.fields.insert("colorMode".into(), json!("cmyk"));
    let mut params = print_params(d);
    assert!(params.get("output").is_none(), "{params}");
    params["dryRun"] = json!(true);
    assert_eq!(app.session.execute("file.print", &params).unwrap()["colour"]["mode"], "cmyk");

    let own = designcraft_engine::cmd::DOCUMENT_CMYK;
    store(&mut app, json!({"colorMode": "cmyk", "colorManagement": {"profile": own}}));
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("printerProfile"), "");
    assert_eq!(print_params(d)["colorManagement"], json!({"handling": "app"}));
}

/// Stores `settings` with the active document as a file from elsewhere has them, checked by nobody.
fn store_unchecked(app: &mut DesignApp, settings: &Value) {
    let settings = designcraft_doc::OutputParams(settings.as_object().unwrap().clone());
    app.session
        .edit(|doc, _| {
            doc.settings.output.set(designcraft_doc::OutputKind::Print, Some(settings));
            Ok(())
        })
        .unwrap();
}

/// Presses Done on the open draft.
fn save(app: &mut DesignApp) -> Result<Value, String> {
    app.ui.dialog.as_mut().unwrap().fields.insert("save".into(), json!(true));
    crate::dialogs::confirm(app)
}

/// Changes one field of the open draft as the control channel does.
fn set(app: &mut DesignApp, key: &str, value: Value) {
    app.ui.dialog.as_mut().unwrap().set_field(key, value);
}

/// What a job that was sent gives back.
fn sent(extra: &Value) -> Value {
    let mut result = json!({"printer": "Office", "pages": 3, "warnings": []});
    result.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    result
}

/// Ends the job of the open draft with `result`, as the spooler would.
fn finish(app: &mut DesignApp, result: Result<Value, String>) -> Result<Value, String> {
    let d = app.ui.dialog.take().unwrap();
    let params = super::job_params(app, &d);
    super::finish(app, d, &params, result)
}

/// A stored member this build doesn't know or refuses stays in the document through Done and Print while its control says
/// what it said when the dialog opened; the dialog names each of them.
#[test]
fn a_refused_stored_value_survives_save() {
    let lost = json!({"copies": 4, "duplex": "sideways", "fromLater": {"a": [1]}, "colorMode": "cmyk", "colorManagement": {"profile": "Press 9"}});
    for print in [false, true] {
        let mut app = kit::app(1, false);
        store_unchecked(&mut app, &lost);
        crate::dialogs::open_print(&mut app);
        let notice = app.ui.dialog.as_ref().unwrap().s(NOTICE);
        for key in ["duplex", "fromLater", "colorManagement"] {
            assert!(notice.contains(key), "{key} is named: {notice}");
        }
        set(&mut app, "copies", json!(5));
        if print {
            finish(&mut app, Ok(sent(&json!({})))).unwrap()
        } else {
            save(&mut app).unwrap()
        };
        let kept = stored(&mut app);
        assert_eq!(kept["copies"], 5);
        for key in ["duplex", "fromLater", "colorMode", "colorManagement"] {
            assert_eq!(kept[key], lost[key], "{key} stays as stored");
        }
    }

    let mut app = kit::app(1, false);
    store_unchecked(&mut app, &lost);
    crate::dialogs::open_print(&mut app);
    for (key, value) in [("duplex", "off"), ("colorMode", "rgb")] {
        set(&mut app, key, json!(value));
    }
    save(&mut app).unwrap();
    let kept = stored(&mut app);
    assert_eq!((&kept["duplex"], &kept["colorMode"]), (&json!("off"), &json!("rgb")));
    assert!(kept["colorManagement"].get("profile").is_none(), "the profile was for the mode it was stored with: {kept}");
    assert_eq!(kept["fromLater"], lost["fromLater"], "no control stands for it");
}

/// A value for each setting a document keeps that isn't its default.
fn good(key: &str) -> Value {
    match key {
        "spreads" | "bleed" | "compressImages" | "tagged" | "textAsBlack" | "grayscale" | "reverseOrder" | "asBitmap" => json!(true),
        "collate" => json!(false),
        "marks" => json!({"crop": true}),
        "standard" => json!("x4"),
        "compression" => json!({"color": {"ppi": 200}}),
        "output" => json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB}),
        "flatten" => json!("medium"),
        "copies" => json!(4),
        "duplex" => json!("longEdge"),
        "scaling" => json!("exact"),
        "colorMode" => json!("gray"),
        "colorManagement" => json!({"handling": "printer"}),
        "sequence" => json!("odd"),
        "sendData" => json!("proxy"),
        "outputResolution" => json!(300),
        "fonts" => json!("complete"),
        "bitmapResolution" => json!(150),
        "pagesPerJob" => json!(5),
        _ => panic!("give `{key}` a good value here"),
    }
}

/// A refusal of the command names its key first, so Print and Done show the section with the row it is about.
#[test]
fn each_refusal_leads_to_the_section_of_its_row() {
    let mut app = kit::app(2, false);
    for (job, section) in [
        (json!({"layouts": ["flatten"]}), "general"),
        (json!({"scaling": "marks"}), "setup"),
        (json!({"standard": "marks"}), "output"),
        (json!({"flatten": "marks"}), "advanced"),
        (json!({"sendData": "copies"}), "graphics"),
        (json!({"colorManagement": {"handling": "copies"}}), "colorManagement"),
    ] {
        let mut dry = job.clone();
        dry["dryRun"] = json!(true);
        let why = app.session.execute("file.print", &dry).expect_err(&job.to_string()).to_string();
        assert_eq!(super::named_section(&why).map(|spec| spec.id), Some(section), "{job}: {why}");
    }
}

/// Every setting a document keeps is in one group, so none is forgotten when the settings are stored.
#[test]
fn every_stored_setting_is_in_one_group() {
    for key in designcraft_engine::cmd::print_stored_keys() {
        assert_eq!(super::settings::GROUPS.iter().flat_map(|group| group.iter()).filter(|other| *other == key).count(), 1, "{key}");
    }
}

/// A field that changes what the draft writes for the group of `key`, with values to try; none for a setting without a
/// control.
fn edits(key: &str) -> Option<(&'static str, [Value; 2])> {
    let on_off = [json!(true), json!(false)];
    Some(match key {
        "colorMode" | "grayscale" | "output" | "colorManagement" | "textAsBlack" => ("colorMode", [json!("rgb"), json!("gray")]),
        "spreads" | "sequence" => ("spreads", on_off),
        "bleed" => ("bleed", on_off),
        "marks" => ("marksPageInfo", on_off),
        "standard" => ("standard", [json!("x1a"), json!("none")]),
        "compressImages" => ("compressImages", on_off),
        "flatten" => ("flatten", [json!("low"), json!("")]),
        "copies" => ("copies", [json!(7), json!(8)]),
        "collate" => ("collate", on_off),
        "duplex" => ("duplex", [json!("shortEdge"), json!("off")]),
        "scaling" => ("scaling", [json!("exact"), json!("shrinkToFit")]),
        "reverseOrder" => ("reverseOrder", on_off),
        "sendData" => ("sendData", [json!("none"), json!("all")]),
        "fonts" => ("fonts", [json!("complete"), json!("subset")]),
        "asBitmap" => ("asBitmap", on_off),
        "bitmapResolution" => ("bitmapResolution", [json!(450), json!(500)]),
        "compression" | "tagged" | "outputResolution" | "pagesPerJob" => return None,
        _ => panic!("say here what changes `{key}`"),
    })
}

/// The settings that decide something together with `key`, itself among them: written here once more, so a mistake in the
/// dialog's own groups shows.
fn together_with(key: &'static str) -> Vec<&'static str> {
    for group in [&["colorMode", "grayscale", "output", "colorManagement", "textAsBlack"][..], &["spreads", "sequence"]] {
        if group.contains(&key) {
            return group.to_vec();
        }
    }
    vec![key]
}

/// Stored settings for [`save_writes_the_groups_that_changed_and_no_others`].
struct Variant {
    /// The setting whose group is looked at.
    key: &'static str,
    settings: Value,
    /// The settings the dialog names as it opens, because it shows something else.
    named: Vec<&'static str>,
    /// The field that changes the group, when it isn't that of [`edits`].
    edit: Option<(&'static str, [Value; 2])>,
}

fn variants() -> Vec<Variant> {
    let mut out = Vec::new();
    let mut add = |key, settings, named: &[&'static str]| out.push(Variant { key, settings, named: named.to_vec(), edit: None });
    for key in designcraft_engine::cmd::print_stored_keys().iter().copied() {
        add(key, json!({ key: good(key) }), &[]);
        add(key, json!({ key: null }), &[]);
        // Off, or its value for none; for the others it is a value of the wrong type.
        let takes_false = good(key).is_boolean() || matches!(key, "standard" | "flatten" | "marks");
        add(key, json!({ key: false }), if takes_false { &[] } else { std::slice::from_ref(&key) });
        let mut strange = vec![json!({"fromLater": 1}), json!(["fromLater"]), json!("fromLater"), json!(-7)];
        if let Value::Object(mut members) = good(key) {
            members.insert("fromLater".into(), json!([1]));
            strange.push(Value::Object(members));
        }
        for value in strange {
            // The dialog has no control for `tagged` and none for a flattener of its own: it hands on what is stored.
            let handed_on = key == "tagged" || (key == "flatten" && value.is_object());
            add(key, json!({ key: value }), if handed_on { &[] } else { std::slice::from_ref(&key) });
        }
    }
    let to_srgb = json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB});
    add("spreads", json!({"spreads": true, "sequence": "odd"}), &["sequence"]);
    add("colorMode", json!({"colorMode": "cmyk", "output": to_srgb}), &["output"]);
    add("colorMode", json!({"colorMode": "cmyk", "output": {"conversion": "none"}}), &[]);
    add("colorMode", json!({"colorMode": "cmyk", "output": {"destination": "  "}, "colorManagement": {"profile": "  "}}), &[]);
    add("colorMode", json!({"colorMode": "cmyk", "grayscale": "yes"}), &["grayscale"]);
    add("colorMode", json!({"colorMode": "later", "grayscale": true}), &["colorMode"]);
    add("colorMode", json!({"colorManagement": {"handling": "later"}, "grayscale": true}), &["colorManagement"]);
    let printer = json!({"handling": "printer"});
    add("colorMode", json!({"colorMode": "cmyk", "grayscale": true, "colorManagement": printer}), &["grayscale"]);
    add("outputResolution", json!({"outputResolution": 9600}), &["outputResolution"]);
    add("bitmapResolution", json!({"bitmapResolution": "high"}), &["bitmapResolution"]);
    add("standard", json!({"standard": ""}), &[]);
    add("standard", json!({"standard": "  "}), &[]);
    add("copies", json!({"copies": 0}), &[]);
    // The dialog would write its neighbor in another way, so it shows when the two become one group.
    add("colorMode", json!({"standard": -7, "colorMode": "gray"}), &["standard"]);
    // PDF/X leaves the conversion into sRGB out, so the printer may handle the colors: valid only beside the standard.
    let beside = Variant {
        key: "colorManagement",
        settings: json!({"standard": "x4", "output": to_srgb}),
        named: Vec::new(),
        edit: Some(("colorHandling", [json!("printer"), json!("app")])),
    };
    // 0.088 mm, and an edit that the third decimal shows.
    let weight = json!({"marks": {"crop": true, "weight": 0.088 * 72.0 / 25.4}});
    let thinner = Variant { key: "marks", settings: weight, named: Vec::new(), edit: Some(("marksWeight", [json!("0.089 mm"), json!("0.087 mm")])) };
    out.extend([beside, thinner]);
    out
}

/// What Done leaves of the stored settings, against the rule: a group stays as it is stored, byte for byte, unless the draft
/// gives it another result, and then it is what the draft says. Whether the window was drawn in between, and what else was
/// edited, makes no difference. Whatever passes the dialog's own checks can be saved, and the dialog opens naming the
/// settings it shows otherwise, and no others.
#[test]
fn save_writes_the_groups_that_changed_and_no_others() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Edit {
        Another,
        Own,
        Undone,
    }

    let mut h = kit::harness(kit::app(3, false));
    for Variant { key, settings, named, edit: own } in variants() {
        let group = together_with(key);
        let edits = own.or_else(|| edits(key));
        for edit in [Edit::Another, Edit::Own, Edit::Undone] {
            for drawn in [false, true] {
                let Some((field, values)) = edits.clone().or((edit == Edit::Another).then_some(("", [Value::Null, Value::Null]))) else { continue };
                let context = format!("{settings}, {edit:?}, drawn {drawn}");
                let app = h.state_mut();
                store_unchecked(app, &settings);
                crate::dialogs::open_print(app);
                let of_group = |d: &crate::dialogs::Dialog| {
                    let params = print_params(d);
                    group
                        .iter()
                        .filter(|key| !params[**key].is_null())
                        .map(|key| ((*key).to_owned(), params[*key].clone()))
                        .collect::<serde_json::Map<_, _>>()
                };
                let opened = app.ui.dialog.as_ref().unwrap().clone();
                let said = opened.s(NOTICE);
                for key in settings.as_object().unwrap().keys() {
                    assert_eq!(said.contains(&format!("`{key}` (")), named.contains(&key.as_str()), "{context}: `{key}` in {said}");
                }
                if edit != Edit::Another {
                    set(app, field, values[0].clone());
                    if of_group(app.ui.dialog.as_ref().unwrap()) == of_group(&opened) {
                        set(app, field, values[1].clone());
                    }
                    assert_ne!(of_group(app.ui.dialog.as_ref().unwrap()), of_group(&opened), "{context}: an edit");
                }
                if edit == Edit::Undone {
                    set(app, field, opened.fields.get(field).cloned().unwrap_or_default());
                }
                let (other, value) = if key == "duplex" { ("fonts", "complete") } else { ("duplex", "off") };
                set(app, other, json!(value));
                if drawn {
                    kit::steps(&mut h, 2);
                }
                let app = h.state_mut();
                let draft = of_group(app.ui.dialog.as_ref().unwrap());
                save(app).unwrap_or_else(|why| panic!("{context}: {why}"));
                let after = stored(app);
                assert_eq!(after[other], value, "{context}");
                let left: serde_json::Map<String, Value> =
                    group.iter().filter_map(|key| Some(((*key).to_owned(), after.get(*key)?.clone()))).collect();
                let (of_it, beside): (Vec<_>, Vec<_>) = settings.as_object().unwrap().iter().partition(|(key, _)| group.contains(&key.as_str()));
                let kept = || of_it.iter().map(|(key, value)| ((*key).clone(), (*value).clone())).collect();
                let expected = if edit == Edit::Own { draft } else { kept() };
                assert_eq!(left, expected, "{context}");
                for (key, value) in beside {
                    assert_eq!(&after[key], value, "{context}: `{key}` is of another group");
                }
                if drawn {
                    kit::steps(&mut h, 1);
                }
            }
        }
    }
}

/// Of two stored settings that contradict each other, the one the dialog doesn't show has no effect when the other one
/// changes.
#[test]
fn a_kept_partner_does_not_come_alive() {
    let to_srgb = json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB});
    for (settings, named, field, value, partner) in [
        (json!({"spreads": true, "sequence": "odd"}), "sequence", "spreads", json!(false), "all"),
        (json!({"colorMode": "cmyk", "output": to_srgb}), "output", "colorMode", json!("unchanged"), ""),
    ] {
        let mut app = kit::app(3, false);
        store_unchecked(&mut app, &settings);
        crate::dialogs::open_print(&mut app);
        let notice = app.ui.dialog.as_ref().unwrap().s(NOTICE);
        assert!(notice.contains(&format!("`{named}` (contradicts")), "{notice}");
        set(&mut app, field, value);
        assert_eq!(print_params(app.ui.dialog.as_ref().unwrap())[named].as_str().unwrap_or_default(), partner);
        save(&mut app).unwrap();
        assert_eq!(stored(&mut app)[named].as_str().unwrap_or_default(), partner);
    }
}

/// What the dialog shows as it is stored is no news, also when it is written as a blank or beside a mode that rules it out.
#[test]
fn a_setting_that_says_nothing_is_not_reported() {
    for settings in [
        json!({"colorMode": "cmyk", "output": {"conversion": "none"}}),
        json!({"output": {"destination": ""}}),
        json!({"standard": ""}),
        json!({"marks": true}),
        json!({"grayscale": true}),
        json!({"duplex": null}),
    ] {
        let mut app = kit::app(1, false);
        store_unchecked(&mut app, &settings);
        crate::dialogs::open_print(&mut app);
        assert_eq!(app.ui.dialog.as_ref().unwrap().s(NOTICE), "", "{settings}");
    }
}

/// Settings a later version stores in shapes this one reads only in part are named, and marks shown as far as they are
/// known; a change of one control takes only its own group.
#[test]
fn settings_understood_in_part_stay_until_their_control_changes() {
    let later = json!({"marks": {"crop": true, "registration": true}, "bleed": [9, 9, 9, 9], "pageNumbering": "section", "printer": "Press"});
    let mut app = kit::app(1, false);
    app.print_dialog.spooler = spooler(two_printers);
    store_unchecked(&mut app, &later);
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    for key in ["marks", "bleed", "pageNumbering", "printer"] {
        assert!(d.s(NOTICE).contains(key), "{key} is named: {}", d.s(NOTICE));
    }
    assert_eq!((d.b("marksCrop"), d.b("bleed")), (true, false));
    // With the printers there, the draft has a printer of its own.
    let mut h = kit::harness(app);
    let app = h.state_mut();
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("printer"), "Office");
    save(app).unwrap();
    let kept = stored(app);
    for key in ["marks", "bleed", "pageNumbering", "printer"] {
        assert_eq!(kept[key], later[key], "`{key}`");
    }
    crate::dialogs::open_print(app);
    set(app, "marksPageInfo", json!(true));
    save(app).unwrap();
    let kept = stored(app);
    assert_eq!((&kept["marks"]["crop"], &kept["marks"]["pageInfo"], kept["marks"].get("registration")), (&json!(true), &json!(true), None));
    assert_eq!(kept["bleed"], later["bleed"]);
}

/// A standard stored by another of its names is the row's choice, and stays as it is stored.
#[test]
fn a_standard_is_shown_whatever_name_it_is_stored_under() {
    let mut app = kit::app(1, false);
    app.run("document.outputSettings", json!({"kind": "print", "settings": {"standard": "PDF/X-4"}})).unwrap();
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.s("standard").as_str(), d.s(NOTICE).as_str()), ("x4", ""));
    save(&mut app).unwrap();
    assert_eq!(stored(&mut app)["standard"], "PDF/X-4");
}

/// The draft belongs to the document it was opened on: with another one active it neither prints nor stores, shows
/// nothing of the other one, and works again once its own is back.
#[test]
fn a_draft_is_not_stored_in_another_document() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    set(&mut app, "copies", json!(7));
    set(&mut app, "section", json!("summary"));
    app.run("file.new", json!({"pages": 2})).unwrap();
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    let mut h = kit::harness(app);
    assert!(says(&h, "The active document changed") && !says(&h, "Slug"), "no summary of the other document");
    let app = h.state_mut();
    assert!(save(app).is_err());
    assert!(crate::dialogs::confirm(app).is_err());
    assert!(kit::journal(&h, "file.print").is_empty());
    let app = h.state_mut();
    assert!(stored(app).is_null(), "the other document has no print settings");
    app.run("file.activate", json!({"index": 0})).unwrap();
    assert!(stored(app).is_null());
    save(app).unwrap();
    assert_eq!(stored(app)["copies"], 7);
}

/// A row shows the value that prints, however the control channel wrote it.
#[test]
fn a_number_in_a_text_row_shows() {
    let mut app = kit::app(4, false);
    let given = json!({"range": "range", "pages": 3, "marksCrop": true, "marksWeight": 0.5, "flatten": 150, "scaling": "", "copies": "2"});
    app.ui.dialog = Some(super::draft(&mut app, given));
    let before = print_params(app.ui.dialog.as_ref().unwrap());
    let mut h = kit::harness(app);
    let shows = |h: &egui_kittest::Harness<'_, DesignApp>, part: &str, text: &str| {
        let mut found = h.query_all_by_label_contains(part).filter(|node| kit::FIELD.contains(&node.accesskit_node().role()));
        assert!(found.any(|node| node.value().as_deref() == Some(text)), "{part} shows {text}");
    };
    shows(&h, "Pages", "3");
    shows(&h, "Copies", "2");
    go(&mut h, "Setup");
    shows(&h, "Scaling", "Shrink to Fit");
    go(&mut h, "Marks and Bleed");
    shows(&h, "Weight", "0.5");
    go(&mut h, "Advanced");
    shows(&h, "Preset", "150");
    assert_eq!(print_params(kit::draft(&h)), before, "showing the values changes none");
}

/// A value a row has no place for shows as it is, for the refusal to be about, and `false` where a menu has no choice for
/// none is the default, in the row and in the job.
#[test]
fn a_value_a_row_cannot_hold_shows_or_is_the_default() {
    for copies in [json!("abc"), json!(2.5), json!(5000)] {
        let mut app = kit::app(1, false);
        app.ui.dialog = Some(super::draft(&mut app, json!({"copies": copies, "duplex": false, "sendData": false, "flatten": false})));
        let mut h = kit::harness(app);
        let shown = copies.as_str().map_or_else(|| copies.to_string(), str::to_owned);
        let is_shown =
            |node: egui_kittest::Node<'_>| kit::FIELD.contains(&node.accesskit_node().role()) && node.value().as_deref() == Some(shown.as_str());
        assert!(h.query_all_by_label_contains("Copies").any(is_shown), "Copies shows {shown}");
        let params = print_params(kit::draft(&h));
        assert_eq!((&params["duplex"], &params["sendData"], &params["flatten"]), (&json!("default"), &json!("all"), &json!(false)));
        assert_eq!(super::refusal(kit::draft(&h)).map(|(section, _)| section.id), Some("general"));
        kit::type_and_commit_named_like(&mut h, "Copies", 0, "3");
        assert_eq!(print_params(kit::draft(&h))["copies"], 3);
        assert!(super::refusal(kit::draft(&h)).is_none());
    }
}

/// A spooler with these queues, for a test.
fn spooler(printers: fn(&str) -> Option<super::super::print_controls::Printers>) -> super::super::print_controls::Spooler {
    super::super::print_controls::Spooler { printers, ..Default::default() }
}

fn two_printers(_: &str) -> Option<super::super::print_controls::Printers> {
    Some(super::super::print_controls::Printers { names: vec!["Office".into(), "Press".into()], default: Some("Office".into()) })
}

/// A job stores its settings with no undo step, so Undo takes back the edit before it and Redo survives. The next Print
/// opens on the printer that job went to, whatever another dialog picked without printing.
#[test]
fn a_job_adds_no_undo_step_and_its_printer_is_remembered() {
    let mut app = kit::app(1, false);
    app.print_dialog.spooler = spooler(two_printers);
    // As Done saves them: an undo step of its own.
    app.run("document.outputSettings", json!({"kind": "print", "settings": {"copies": 2}})).unwrap();
    app.run("layout.pages.insert", json!({})).unwrap();
    app.run("layout.pages.insert", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    // As if saved here, so that only the print can mark the document modified.
    let st = app.session.active_mut().unwrap();
    st.saved_doc = st.doc.clone();
    let pages = |app: &DesignApp| app.session.active().unwrap().doc.page_count();
    let before = pages(&app);
    app.ui.dialog = Some(super::draft(&mut app, json!({"printer": "Press", "copies": 3})));
    finish(&mut app, Ok(sent(&json!({"printer": "Press"})))).unwrap();
    assert!(app.session.active().unwrap().is_dirty());
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!((pages(&app), &stored(&mut app)["copies"]), (before + 1, &json!(3)));
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((pages(&app), &stored(&mut app)["copies"]), (before - 1, &json!(3)));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(stored(&mut app), Value::Null, "undoing Done still takes its settings back");

    // Done with another printer picked prints nothing, so it isn't remembered.
    let mut picked = super::draft(&mut app, json!({"printer": "Office"}));
    picked.fields.insert(super::SAVE.into(), json!(true));
    super::confirm(&mut app, picked).unwrap();
    let d = super::draft(&mut app, json!({}));
    assert_eq!(d.s("printer"), "Press");
}

/// Any change of the draft takes a refusal away, another printer as much as a setting, and it doesn't come back.
#[test]
fn another_printer_takes_the_refusal_away() {
    let mut app = kit::app(1, false);
    app.print_dialog.spooler = spooler(two_printers);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    assert_eq!(kit::draft(&h).s("printer"), "Office", "the system's default");
    set(h.state_mut(), "marksCrop", json!(true));
    set(h.state_mut(), "marksWeight", json!("abc"));
    kit::steps(&mut h, 2);
    kit::click(&mut h, BUTTON, "Print", 0);
    kit::steps(&mut h, 2);
    let why = "Enter the mark weight as a measure.";
    assert!(says(&h, why));
    kit::pick_named_like(&mut h, "Printer", 0, "Press");
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!((d.s("printer"), d.s("status"), d.s("statusSection")), ("Press".to_owned(), String::new(), String::new()));
    assert!(!says(&h, why));
}

/// A lookup that fails keeps the printers, the printer and what was chosen for it, and says so. A printer that is gone
/// is replaced only when Refresh asked, and a paper goes once the queue says it lacks it.
#[test]
fn a_failed_lookup_changes_nothing() {
    let mut app = kit::app(1, false);
    app.print_dialog.spooler = spooler(two_printers);
    app.ui.dialog = Some(super::draft(&mut app, json!({"printer": "Press", "driverOptions": {"Tray": "Two"}})));
    let mut h = kit::harness(app);
    h.state_mut().print_dialog.spooler = spooler(|_| None);
    kit::click(&mut h, BUTTON, "Refresh", 0);
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!((d.s("printer"), &d.fields["printers"]), ("Press".to_owned(), &json!(["Office", "Press"])));
    assert!(d.fields.contains_key("driverOptions"));
    assert!(says(&h, "The printers could not be read"));

    h.state_mut().print_dialog.spooler = spooler(|_| Some(super::super::print_controls::Printers { names: vec!["Office".into()], default: None }));
    kit::click(&mut h, BUTTON, "Refresh", 0);
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!(d.s("printer"), "Office");
    assert!(d.s(NOTICE).contains("Press") && !d.fields.contains_key("driverOptions"), "{}", d.s(NOTICE));

    // Picked for the job, a printer the first list lacks stays; the one used last gives way to the default.
    for (given, expected) in [(json!({"printer": "Hidden"}), "Hidden"), (json!({}), "Office")] {
        let mut app = kit::app(1, false);
        app.ui.print_printer = "Gone".into();
        app.print_dialog.spooler = spooler(two_printers);
        app.ui.dialog = Some(super::draft(&mut app, given));
        let h = kit::harness(app);
        assert_eq!(kit::draft(&h).s("printer"), expected);
    }
}

/// Naming the printer the draft has is a choice of it too: it stays when the list, which comes later, lacks it. Null leaves
/// the printer or the paper out, and is never a name.
#[test]
fn a_printer_named_again_is_chosen_and_null_is_none() {
    let mut app = kit::app(1, false);
    app.ui.print_printer = "Hidden".into();
    app.print_dialog.spooler = spooler(two_printers);
    crate::dialogs::open_print(&mut app);
    set(&mut app, "printer", json!("Hidden"));
    let mut h = kit::harness(app);
    assert_eq!(kit::draft(&h).s("printer"), "Hidden");

    set(h.state_mut(), "media", Value::Null);
    set(h.state_mut(), "printer", Value::Null);
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!((&print_params(d)["printer"], print_params(d).get("media").filter(|v| !v.is_null())), (&Value::Null, None));
    assert_eq!(d.s("status"), "");

    let given = json!({"printer": null, "media": null, "copies": null});
    let app = h.state_mut();
    app.ui.print_printer = String::new();
    let draft = super::draft(app, given);
    app.ui.dialog = Some(draft);
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!((d.s("printer"), d.s("status"), &print_params(d)["copies"]), ("Office".to_owned(), String::new(), &json!(1)));
}

/// A chosen paper keeps its row while the queue can't say what it offers, and goes, with a word about it, once the queue
/// says it lacks it.
#[cfg(unix)]
#[test]
fn a_paper_the_queue_lacks_is_dropped_and_said() {
    let mut app = kit::app(1, false);
    app.print_dialog.spooler = super::super::print_controls::Spooler { papers: |_| None, ..spooler(two_printers) };
    app.ui.dialog = Some(super::draft(&mut app, json!({"printer": "Press", "media": "A4", "section": "setup"})));
    let mut h = kit::harness(app);
    assert_eq!(kit::draft(&h).s("media"), "A4");
    assert!(kit::picker_shows(&h, "Paper Size", "A4") && says(&h, "paper sizes could not be read"));
    h.state_mut().print_dialog.spooler =
        super::super::print_controls::Spooler { papers: |_| Some(vec![("Letter".into(), "Letter".into())]), ..spooler(two_printers) };
    kit::click(&mut h, BUTTON, "Retry", 0);
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!(d.s("media"), "");
    assert!(d.s(NOTICE).contains("A4"), "{}", d.s(NOTICE));
}

/// A layout the document no longer has is refused on General, whatever its name reads like, and has a tick to take away.
#[test]
fn a_layout_that_is_gone_is_refused_on_general() {
    let mut app = kit::app(1, false);
    for name in ["Gone", "flatten"] {
        app.ui.dialog = Some(super::draft(&mut app, json!({"range": "layouts", "layouts": [name], "section": "output"})));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.s("section"), "general", "{name}");
        assert!(d.s("status").contains(name), "{}", d.s("status"));
    }
    let h = kit::harness(app);
    assert!(h.query_by_role_and_label(Role::CheckBox, "flatten").is_some());
    assert_eq!(super::named_section("file.print: `layouts`: no layout `flatten`").map(|spec| spec.id), Some("general"));
    assert_eq!(super::named_section("the spooler is busy").map(|spec| spec.id), None);
}

/// A job that was sent keeps its settings and says what it left out or changed; one that failed, also after some of its
/// parts went out, keeps the dialog open and stores nothing.
#[test]
fn a_sent_job_stores_and_reports_and_a_failed_one_does_neither() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    set(&mut app, "copies", json!(3));
    for why in ["file.print: printer offline", "file.print: The spooler acknowledged 1 of 2 jobs before an error: printer offline"] {
        assert!(finish(&mut app, Err(why.into())).is_err());
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), why);
        assert!(stored(&mut app).is_null(), "{why}");
    }
    assert!(finish(&mut app, Err("invalid parameters for `file.print`: the paper is gone".into())).is_err());
    assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "the paper is gone", "without the command's name");
    finish(&mut app, Ok(sent(&json!({"warnings": ["Text is overset"], "skippedHidden": 2})))).unwrap();
    assert_eq!(stored(&mut app)["copies"], 3);
    let alert = app.ui.dialog.take().expect("the warnings show");
    assert_eq!(alert.id, "alert");
    assert!(alert.s("message").contains("Text is overset"), "{}", alert.s("message"));
    assert!(app.ui.status.contains("Submitted") && app.ui.status.contains("2 pages on hidden spreads"), "{}", app.ui.status);
    let announced = app.ui.status_announce.take().unwrap();
    assert!(announced.contains(app.ui.status.trim_end_matches('.')) && announced.contains("Text is overset"), "{announced}");

    crate::dialogs::open_print(&mut app);
    finish(&mut app, Ok(sent(&json!({})))).unwrap();
    assert!(app.ui.dialog.is_none(), "nothing to report, nothing in the way");

    // What only follows from the settings stays in the Summary.
    let of_settings = json!({"warnings": ["Colors are converted twice", "Page 1 is coarser"], "settingWarnings": ["Colors are converted twice"]});
    crate::dialogs::open_print(&mut app);
    finish(&mut app, Ok(sent(&of_settings))).unwrap();
    let alert = app.ui.dialog.take().expect("the page that came out otherwise shows");
    assert_eq!(alert.s("message"), "Page 1 is coarser");
    assert!(!app.ui.status_announce.take().unwrap().contains("twice"));
    crate::dialogs::open_print(&mut app);
    finish(&mut app, Ok(sent(&json!({"warnings": ["Colors are converted twice"], "settingWarnings": ["Colors are converted twice"]})))).unwrap();
    assert!(app.ui.dialog.is_none(), "no alert for the settings alone");
}

/// A printer or a layout may be named like one of our words: the Summary leaves names as they are.
#[test]
fn the_summary_leaves_names_alone() {
    let mut app = kit::app(1, false);
    app.ui.language = "de".into();
    assert_ne!(crate::i18n::tr("de", "None"), "None", "the catalog has the word");
    let d = super::draft(&mut app, json!({"printer": "None", "section": "summary"}));
    let rows = (super::section("summary").unwrap().rows)(&mut app, &d);
    let printer = rows.iter().find(|row| row.key == "summary.printer").expect("the printer's line");
    assert!(format!("{:?}", printer.kind).contains("\"None\""), "{:?}", printer.kind);
}

/// PDF output settings stored with the document convert the colours although the dialog has no control for them: Output and
/// Color Management say so, and the printer can't be left to determine the colours until a mode replaces them.
#[test]
fn a_stored_conversion_is_said_and_rules_the_printer_out() {
    let mut app = kit::app(1, false);
    let press = designcraft_color::cms::GENERIC_CMYK;
    let settings = json!({"output": {"conversion": "destination", "destination": press}});
    app.run("document.outputSettings", json!({"kind": "print", "settings": settings})).unwrap();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    go(&mut h, "Output");
    assert!(says(&h, press), "Output names the destination");
    go(&mut h, "Color Management");
    assert!(says(&h, "converted twice"));
    let refused = |h: &mut egui_kittest::Harness<'_, DesignApp>, mode: &str| {
        let fields = &mut h.state_mut().ui.dialog.as_mut().unwrap().fields;
        fields.insert("colorHandling".into(), json!("printer"));
        fields.insert("colorMode".into(), json!(mode));
        kit::steps(h, 3);
        super::refusal(kit::draft(h)).map(|(section, _)| section.id)
    };
    assert_eq!(refused(&mut h, "unchanged"), Some("colorManagement"));
    assert!(!says(&h, "sends them unchanged"));
    assert_eq!(refused(&mut h, "rgb"), None, "the mode replaces the stored conversion");
    assert!(says(&h, "writes the pages in sRGB"));
}

/// A PDF standard that writes every colour as CMYK converts them as the stored settings do, and grey pages name no profile.
#[test]
fn the_notes_say_what_the_file_holds() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    let set = |h: &mut egui_kittest::Harness<'_, DesignApp>, fields: &[(&str, &str)]| {
        for (key, value) in fields {
            h.state_mut().ui.dialog.as_mut().unwrap().fields.insert((*key).into(), json!(value));
        }
        kit::steps(h, 3);
    };
    go(&mut h, "Output");
    assert!(!says(&h, "the colors are written in"));
    set(&mut h, &[("standard", "x1a")]);
    assert!(says(&h, "the colors are written in the document's CMYK"));
    set(&mut h, &[("colorMode", "gray")]);
    assert!(!says(&h, "the colors are written in"), "gray pictures are in no CMYK profile");
    set(&mut h, &[("colorMode", "unchanged"), ("colorHandling", "printer")]);
    assert_eq!(super::refusal(kit::draft(&h)).map(|(section, _)| section.id), Some("colorManagement"));
    set(&mut h, &[("colorMode", "gray")]);
    assert!(super::refusal(kit::draft(&h)).is_none(), "pictures are sent without the standard");
    go(&mut h, "Color Management");
    assert!(says(&h, "gray pictures"));
}
