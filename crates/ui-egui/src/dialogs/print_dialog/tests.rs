//! The Print dialog, driven as a user drives it.

use super::super::table_layout_kit as kit;
use super::host::NOTICE;
use super::settings::{stored_form, to_store};
use super::{print_params, print_seed};
use crate::DesignApp;
use egui::accesskit::{Live, Role};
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
        let said = [node.label(), node.value(), node.description()];
        said.into_iter().flatten().any(|said| said.contains(text))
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
    kit::click(&mut h, RADIO, "Scale:", 0);
    go(&mut h, "Marks and Bleed");
    kit::click(&mut h, CHECK, "Use Document Bleed Settings", 0);
    kit::click(&mut h, CHECK, "Crop Marks", 0);
    kit::click(&mut h, CHECK, "Page Information", 0);
    kit::pick_named_like(&mut h, "Weight", 0, "0.5 pt");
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
pub(super) fn click_announcements(h: &mut egui_kittest::Harness<'_, DesignApp>, role: Role, label: &str) -> Vec<String> {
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
    let mut app = kit::app(1, false);
    let values: &[(&str, &[Value])] = &[
        ("copies", &[json!(1), json!(7), json!(999)]),
        ("collate", &[json!(true), json!(false)]),
        ("duplex", &[json!("default"), json!("off"), json!("longEdge"), json!("shortEdge")]),
        ("scaling", &[json!("shrinkToFit"), json!("exact")]),
        ("colorMode", &[json!("unchanged"), json!("gray"), json!("rgb"), json!("cmyk"), json!("separations")]),
        ("inks", &[json!([{"ink": "Gold", "print": false}, {"ink": "Cyan", "frequency": 62.5, "angle": 15}])]),
        ("allSpotsToProcess", &[json!(false), json!(true)]),
        ("plateResolution", &[json!(150), json!(1200)]),
        ("separationsOutput", &[json!("plates"), json!("proof")]),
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
        ("bleed", &[json!(false), json!(true), json!([8.504, 0.0, 14.173, 432.0]), json!([3.0, 3.0, 3.0, 3.0])]),
        ("slug", &[json!(true), json!([0.0, 40.0, 1.0 / 3.0, 10.0])]),
        (
            "marks",
            &[
                json!(true),
                json!(false),
                json!({"crop": true}),
                json!({"crop": false, "bleed": true, "pageInfo": true, "weight": 0.1, "offset": 7.77}),
                json!({"crop": true, "bleed": false, "pageInfo": false, "weight": 1.0 / 3.0, "offset": 25.4}),
                json!({"registration": true, "colorBars": true, "type": "japanese", "offset": 720.0}),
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
        // Their defaults are left out of the job.
        ("printBlankPages", &[json!(false)]),
        ("layers", &[json!("visible"), json!("all")]),
        ("nonPrinting", &[json!(true)]),
        ("guides", &[json!({"rulers": true, "baselineGrid": false}), json!({"rulers": true, "baselineGrid": true})]),
        ("compression", &[json!({"color": {"downsample": "bicubic", "ppi": 150}})]),
        ("tagged", &[json!(true)]),
    ];
    // What `file.print` reads `marks` as: a member left out is off, or its default measure.
    let whole = |marks: &Value| {
        let on = marks == &json!(true);
        let member = |key: &str, default: Value| marks.get(key).cloned().unwrap_or(default);
        let mut whole = json!({"crop": member("crop", json!(on)), "bleed": member("bleed", json!(on)), "pageInfo": member("pageInfo", json!(on)),
            "weight": member("weight", json!(0.25)), "offset": member("offset", json!(6.0))});
        for key in ["registration", "colorBars", "type"] {
            if let Some(v) = marks.get(key) {
                whole[key] = v.clone();
            }
        }
        whole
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
        let mut d = crate::dialogs::Dialog::new("print", json!({"section": "output"}));
        d.unit = unit;
        d.fields.insert(super::DOCUMENT.into(), crate::object_style_dialog::document_key(&app));
        print_seed(&mut d, &given);
        // As the dialog does before it shows the draft and before it stores it.
        super::separations::settle(&mut app, &mut d);
        let back = to_store(&d, &print_params(&d));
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
    kit::type_and_commit_named_like(&mut h, "Offset", 0, "abc");
    go(&mut h, "General");
    kit::click(&mut h, BUTTON, "Print", 0);
    kit::steps(&mut h, 2);
    let why = "Enter the mark offset as a measure.";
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

/// Separations: the Screening menu and the ink list say the same thing, the job carries only what the user changed, the
/// list follows Convert All Spots to Process and says so, and Done brings every choice back.
#[test]
fn separations_screen_and_choose_inks_for_the_job() {
    let mut app = kit::app(1, false);
    let gold = json!({"name": "Gold", "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 10}});
    app.run("swatch.create", gold).unwrap();
    let before = app.session.active().unwrap().doc.inks.clone();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    go(&mut h, "Output");
    assert!(picker_disabled(&h, "Screening") && picker_disabled(&h, "Flip"), "dimmed for composite pages, not gone");
    kit::pick_named_like(&mut h, "Color", 0, "Separations");
    kit::steps(&mut h, 2);
    assert!(!picker_disabled(&h, "Screening") && !picker_disabled(&h, "Flip"));
    assert!(!kit::shows(&h, "Proof of the plates"), "only a script or stored settings ask for one");
    assert!(says(&h, "Film: right reading with the emulsion facing you, positive"));
    assert!(print_params(kit::draft(&h)).get("inks").is_none(), "nothing is set for the job yet");

    kit::pick_named_like(&mut h, "Screening", 0, "85 lpi / 1200 dpi");
    kit::steps(&mut h, 2);
    let params = print_params(kit::draft(&h));
    let inks = params["inks"].as_array().unwrap();
    assert!(inks.len() == 5 && inks.iter().all(|ink| ink["frequency"] == 85), "{params}");
    assert_eq!(params["plateResolution"].as_f64(), Some(1200.0));

    kit::type_and_commit(&mut h, "Frequency: Black", 0, "100");
    kit::steps(&mut h, 2);
    assert!(kit::picker_shows(&h, "Screening", "Custom"));
    let set = |h: &egui_kittest::Harness<'_, DesignApp>, ink: &str| {
        let params = print_params(kit::draft(h));
        params["inks"].as_array().into_iter().flatten().find(|entry| entry["ink"] == ink).cloned()
    };
    assert_eq!((set(&h, "Black").unwrap()["frequency"].as_i64(), set(&h, "Cyan").unwrap()["frequency"].as_i64()), (Some(100), Some(85)));
    kit::pick_named_like(&mut h, "Screening", 0, "Default");
    kit::steps(&mut h, 2);
    let params = print_params(kit::draft(&h));
    assert!(params.get("inks").is_none(), "{params}");
    assert_eq!(params["plateResolution"].as_f64(), Some(1200.0), "Default keeps the resolution");

    let said = click_announcements(&mut h, Role::CheckBox, "Convert All Spots to Process");
    kit::steps(&mut h, 2);
    assert!(!kit::shows(&h, "Frequency: Gold") && kit::shows(&h, "Frequency: Cyan"), "Gold has no plate");
    assert_eq!(print_params(kit::draft(&h))["allSpotsToProcess"], true);
    assert!(said.iter().any(|said| said == "Ink list updated: 4 inks print"), "{said:?}");
    assert_eq!(h.state().session.active().unwrap().doc.inks, before, "the document's inks are its own");

    kit::pick_named_like(&mut h, "Flip", 0, "Horizontal");
    kit::click(&mut h, CHECK, "Negative", 0);
    kit::steps(&mut h, 1);
    assert!(says(&h, "Film: wrong reading (mirrored), negative"));
    kit::click(&mut h, BUTTON, "Done", 0);
    crate::dialogs::open_print(h.state_mut());
    let d = h.state().ui.dialog.as_ref().unwrap();
    assert!(d.s("status").is_empty(), "every stored choice is used: {}", d.s("status"));
    assert_eq!((d.s("colorMode"), d.s("flip"), d.b("negative")), ("separations".to_owned(), "horizontal".to_owned(), true));
    assert!(d.b("allSpotsToProcess"));
}

/// A proof of the plates that a script or the document asks for can be turned back into plates, and into a proof again.
#[test]
fn a_proof_that_was_asked_for_can_be_ended() {
    let mut app = kit::app(1, false);
    let draft = super::draft(&mut app, json!({"colorMode": "separations", "separationsOutput": "proof", "section": "output"}));
    app.ui.dialog = Some(draft);
    let mut h = kit::harness(app);
    kit::steps(&mut h, 2);
    assert!(picker_disabled(&h, "Screening"));
    for (choice, sent) in [("Plates", "plates"), ("Proof of the plates", "proof")] {
        kit::click(&mut h, RADIO, choice, 0);
        assert_eq!(print_params(kit::draft(&h))["separationsOutput"], sent);
    }
}

/// What is set for an ink counts only while the job makes plates, and never blocks it where no field shows it.
#[test]
fn ink_settings_apply_to_plates_only() {
    let mut app = kit::app(1, false);
    let mut draft = |fields: Value| super::draft(&mut app, fields);
    // A Screening choice the control channel makes needs no showing of the dialog.
    let d = draft(json!({"colorMode": "separations", "screening": "60/600"}));
    let params = print_params(&d);
    let inks = params["inks"].as_array().unwrap();
    assert!(inks.len() == 4 && inks.iter().all(|ink| ink["frequency"] == 60), "{params}");
    assert!(super::refusal(&draft(json!({"colorMode": "separations", "screening": "70/600"}))).is_some());

    let too_coarse = json!([{"ink": "Black", "frequency": "5"}, {"ink": "Cyan", "print": false}]);
    let d = draft(json!({"colorMode": "separations", "inks": too_coarse}));
    assert!(super::refusal(&d).unwrap().1.contains("Black"));
    for fields in
        [json!({"colorMode": "rgb", "inks": too_coarse}), json!({"colorMode": "separations", "separationsOutput": "proof", "inks": too_coarse})]
    {
        let d = draft(fields.clone());
        assert!(super::refusal(&d).is_none(), "{fields}");
        assert_eq!(to_store(&d, &print_params(&d))["inks"], json!([{"ink": "Cyan", "print": false}]), "what can be stored stays: {fields}");
    }
    // Nothing shows an ink that isn't in the document.
    let d = draft(json!({"colorMode": "separations", "section": "output", "inks": [{"ink": "Gone", "frequency": "5"}]}));
    assert!(super::refusal(&d).is_none());
}

/// A number that can't be used turns Print off while the ink list shows it, and only then.
#[test]
fn only_numbers_in_the_ink_list_hold_print_back() {
    let (gone, cyan) = (json!({"ink": "Gone", "frequency": "5"}), json!({"ink": "Cyan", "frequency": "80"}));
    for (inks, on) in [
        (json!([gone]), true),
        (json!([{"ink": "Gone", "angle": "steep"}]), true),
        (json!([gone, cyan]), true),
        (json!([{"ink": "Cyan", "frequency": "5"}]), false),
        (json!([{"ink": "cyan", "angle": "steep"}]), false),
        (json!([gone, {"ink": "Black", "frequency": "5"}]), false),
    ] {
        let mut app = kit::app(1, false);
        let d = super::draft(&mut app, json!({"colorMode": "separations", "section": "output", "inks": inks}));
        app.ui.dialog = Some(d);
        let h = kit::harness(app);
        assert_eq!(h.get_by_role_and_label(Role::Button, "Print").accesskit_node().is_disabled(), !on, "{inks}");
    }
}

/// An ink with several entries, which only a script gives, prints and is stored with the one its row shows; an ink that isn't in
/// the list keeps its own.
#[test]
fn a_job_takes_the_ink_settings_that_the_rows_show() {
    for (inks, taken) in [
        (json!([{"ink": "Cyan", "frequency": "80"}, {"ink": "cyan", "frequency": "5"}]), json!([{"ink": "Cyan", "frequency": 80}])),
        (json!([{"ink": "cyan", "frequency": "80"}, {"ink": "Cyan", "frequency": "70"}]), json!([{"ink": "cyan", "frequency": 80}])),
        (
            json!([{"ink": "Gone", "angle": "15"}, {"ink": "Black", "print": false}, {"ink": "Black", "angle": "steep"}]),
            json!([{"ink": "Gone", "angle": 15}, {"ink": "Black", "print": false}]),
        ),
        (
            json!([{"ink": "Cyan", "frequency": "80"}, {"ink": "Black", "frequency": "70"}]),
            json!([{"ink": "Cyan", "frequency": 80}, {"ink": "Black", "frequency": 70}]),
        ),
    ] {
        let mut app = kit::app(1, false);
        let d = super::draft(&mut app, json!({"colorMode": "separations", "section": "output", "inks": inks}));
        assert!(super::refusal(&d).is_none(), "{inks}");
        let params = print_params(&d);
        assert_eq!(params["inks"], taken, "{inks}");
        app.session.execute("file.printSummary", &params).unwrap();
        assert_eq!(to_store(&d, &params)["inks"], taken, "stored: {inks}");
    }
    // A spot ink whose name is a process ink's in another case has a row, and an entry, of its own.
    let mut app = kit::app(1, false);
    app.run("swatch.create", json!({"name": "cyan", "spot": true, "color": {"c": 0, "m": 50, "y": 0, "k": 0}})).unwrap();
    app.run("frame.create", json!({"rect": [10, 10, 100, 100], "fill": "cyan"})).unwrap();
    let inks = json!([{"ink": "Cyan", "frequency": 80}, {"ink": "cyan", "frequency": 70}]);
    let d = super::draft(&mut app, json!({"colorMode": "separations", "section": "output", "inks": inks}));
    assert_eq!(print_params(&d)["inks"], inks);
}

/// A document whose stored settings have `flatten: true` prints from the dialog, which shows the resolution it stands for.
#[test]
fn a_stored_flatten_of_true_prints_from_the_dialog() {
    let mut app = kit::app(1, false);
    store_unchecked(&mut app, &json!({"flatten": true, "copies": 2}));
    crate::dialogs::open_print(&mut app);
    let params = super::job_params(&app, app.ui.dialog.as_ref().unwrap());
    assert_eq!((&params["flatten"], &params["copies"]), (&json!(300), &json!(2)));
    app.session.execute("file.printSummary", &params).unwrap();
}

/// A stored setting of the wrong type that the dialog has no control for doesn't stop the job, and stays as stored.
#[test]
fn a_stored_setting_of_the_wrong_type_does_not_stop_the_job() {
    let mut app = kit::app(1, false);
    store_unchecked(&mut app, &json!({"tagged": "yes", "spreads": "yes", "standard": 5}));
    crate::dialogs::open_print(&mut app);
    let params = super::job_params(&app, app.ui.dialog.as_ref().unwrap());
    app.session.execute("file.printSummary", &params).unwrap();
    set(&mut app, "copies", json!(5));
    save(&mut app).unwrap();
    let kept = stored(&mut app);
    assert_eq!((&kept["copies"], &kept["tagged"]), (&json!(5), &json!("yes")));
}

/// Tabs until the ink list's first row has the focus.
fn tab_to_the_inks(h: &mut egui_kittest::Harness<'_, DesignApp>) {
    for _ in 0..60 {
        if h.query_by(|node| node.is_focused() && node.label().as_deref() == Some("Cyan")).is_some() {
            return;
        }
        kit::key(h, egui::Key::Tab, egui::Modifiers::NONE);
        kit::steps(h, 2);
    }
    panic!("Tab reaches the list");
}

/// Enter on a row of the ink list answers the dialog as the Print button does, here with a refusal.
#[test]
fn enter_on_an_ink_prints() {
    let mut app = kit::app(1, false);
    let mut d = super::draft(&mut app, json!({"colorMode": "separations", "section": "output", "marksCrop": true}));
    d.fields.insert("marksOffset".into(), json!("abc"));
    app.ui.dialog = Some(d);
    let mut h = kit::harness(app);
    tab_to_the_inks(&mut h);
    assert_eq!(kit::draft(&h).s("section"), "output");
    kit::key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    kit::steps(&mut h, 3);
    assert_eq!(kit::draft(&h).s("section"), "marksAndBleed");
    assert!(says(&h, "Enter the mark offset as a measure."));
}

/// The ink list by keyboard: arrows go through the inks, Space flips one, Right reaches its frequency, Enter keeps the text and
/// doesn't print, and Tab leaves the list.
#[test]
fn the_ink_list_works_by_keyboard() {
    use egui::{Event, Key, Modifiers};
    let mut app = kit::app(1, false);
    let d = super::draft(&mut app, json!({"colorMode": "separations", "section": "output"}));
    app.ui.dialog = Some(d);
    let mut h = kit::harness(app);
    let focused = |h: &egui_kittest::Harness<'_, DesignApp>, name: &str| {
        h.query_by(|node| node.is_focused() && node.label().as_deref() == Some(name)).is_some()
    };
    let press = |h: &mut egui_kittest::Harness<'_, DesignApp>, key: Key| {
        kit::key(h, key, Modifiers::NONE);
        kit::steps(h, 2);
    };
    tab_to_the_inks(&mut h);
    press(&mut h, Key::ArrowDown);
    assert!(focused(&h, "Magenta"));
    press(&mut h, Key::Space);
    press(&mut h, Key::ArrowRight);
    assert!(focused(&h, "Frequency: Magenta"));
    kit::event(&mut h, Event::Text("80".to_owned()));
    press(&mut h, Key::Enter);
    let params = print_params(kit::draft(&h));
    assert_eq!(params["inks"], json!([{"ink": "Magenta", "print": false, "frequency": 80}]));
    assert!(kit::journal(&h, "file.print").is_empty(), "Enter in the field prints nothing");
    // Space in a field is text, and leaves the ink's plate as it is.
    press(&mut h, Key::Space);
    assert_eq!(print_params(kit::draft(&h))["inks"][0]["print"], json!(false));
    press(&mut h, Key::Tab);
    assert!(!["Cyan", "Magenta", "Frequency: Magenta", "Angle: Magenta"].iter().any(|name| focused(&h, name)), "Tab leaves the list");
}

/// The Ink Manager opened from Print gives the draft back, on OK and on Cancel, and the ink list shows its edits.
#[test]
fn the_ink_manager_returns_to_the_print_dialog() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    kit::type_and_commit_named_like(&mut h, "Copies", 0, "3");
    go(&mut h, "Output");
    kit::pick_named_like(&mut h, "Color", 0, "Separations");
    kit::steps(&mut h, 2);
    for button in ["Cancel", "OK"] {
        kit::click(&mut h, BUTTON, "Ink Manager…", 0);
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).id, crate::ink_manager::ID);
        // Cyan's plate, the first row, is switched off.
        h.state_mut().ui.dialog.as_mut().unwrap().fields["rows"][0]["print"] = json!(false);
        kit::steps(&mut h, 1);
        kit::click(&mut h, BUTTON, button, 0);
        kit::steps(&mut h, 3);
        let cyan = h.state_mut().session.execute("file.printInks", &json!({})).unwrap()["inks"][0]["print"].clone();
        assert_eq!(cyan, button == "Cancel", "{button}");
        assert_eq!(kit::draft(&h).fields["_inkList"][0]["print"], cyan, "the list shows the document's setting after {button}");
        let d = kit::draft(&h);
        assert_eq!((d.id.as_str(), d.s("copies"), d.s("colorMode")), ("print", "3".to_owned(), "separations".to_owned()), "{button}");
    }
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
/// those are refused where Collate is, until it or the groups are off; Done then takes the groups off the document.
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
    set(&mut app, "collate", json!(true));
    app.ui.print_section = "advanced".into();
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("section".into(), json!("advanced"));
    let mut h = kit::harness(app);
    kit::click(&mut h, CHECK, "Split into jobs of 2 pages", 0);
    assert_eq!(refusal(h.state()), None, "one job");
    kit::click(&mut h, BUTTON, "Done", 0);
    let kept = h.state_mut().run("document.outputSettings", json!({"kind": "print"})).unwrap();
    assert_eq!((&kept["settings"]["pagesPerJob"], &kept["settings"]["outputResolution"]), (&Value::Null, &json!(300)));
    crate::dialogs::open_print(h.state_mut());
    kit::steps(&mut h, 2);
    assert!(kit::draft(&h).fields.get("pagesPerJob").is_none_or(Value::is_null), "nothing to take away");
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
    // A page that isn't blank.
    app.run("frame.create", json!({"rect": [50, 50, 90, 90]})).unwrap();
    app.run("object.fill", json!({"swatch": "[Black]"})).unwrap();
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    let plain = |label: &str| label.trim_end_matches(':').to_owned();
    let mut seen = std::collections::BTreeSet::new();
    for given in [
        json!({"copies": 2, "textAsBlack": true, "asBitmap": true, "media": "A4", "printer": "Office", "range": "layouts", "layouts": ["Wide"], "separateJobs": true}),
        json!({"colorMode": "cmyk", "preserveCmyk": true}),
        json!({"colorMode": "rgb", "preserveRgb": true}),
        json!({"colorMode": "gray", "flip": "horizontal", "simulateOverprint": true, "guidesOn": true, "printBlankPages": false, "slug": true}),
        json!({"colorMode": "separations", "allSpotsToProcess": true, "paperSize": "paper:a5", "position": "topLeft", "scaling": "exact"}),
        json!({"tile": "auto", "scaling": "exact", "separateSizes": true, "paperSize": "paper:a5"}),
        json!({"thumbnails": true, "parentPages": true, "marksCrop": true, "layers": "all", "nonPrinting": true}),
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
                    // A sentence of the dialog, not a control.
                    "film" => continue,
                    "pages" => "range",
                    "paper" | "media" => "paperSize",
                    "guides" => "guidesOn",
                    "tile" => "tiled",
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
        "pages",
        "layouts",
        "sequence",
        "spreads",
        "parentPages",
        "layers",
        "printBlankPages",
        "guides",
        "media",
        "paper",
        "position",
        "thumbnails",
        "tile",
        "slug",
        "screening",
        "allSpotsToProcess",
        "flip",
        "negative",
        "simulateOverprint",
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

/// A dialog on a document of `facing` pages in millimetres with its own bleed and slug, at Marks and Bleed.
fn marks_section(facing: bool) -> egui_kittest::Harness<'static, DesignApp> {
    let mut app = kit::app(2, facing);
    app.session
        .edit(|doc, _| {
            doc.settings.horizontal_units = designcraft_geom::Unit::Millimeters;
            (doc.settings.bleed, doc.settings.slug) = ([9.0, 9.0, 12.0, 5.0], [28.0; 4]);
            Ok(())
        })
        .unwrap();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    go(&mut h, "Marks and Bleed");
    h
}

/// All Printer's Marks stands for the five marks: mixed while only some are on, and ticking it then turns them all on.
/// Without a mark there is nothing to set.
#[test]
fn all_printers_marks_follows_and_sets_the_marks() {
    const ALL: &str = "All Printer's Marks";
    let mut h = marks_section(false);
    let state = |h: &egui_kittest::Harness<'_, DesignApp>| h.get_by_role_and_label(Role::CheckBox, ALL).accesskit_node().toggled();
    let on = |h: &egui_kittest::Harness<'_, DesignApp>| -> Vec<String> {
        let marks = print_params(kit::draft(h))["marks"].clone();
        marks.as_object().unwrap().iter().filter(|(_, v)| **v == true).map(|(key, _)| key.clone()).collect()
    };
    assert!(picker_disabled(&h, "Weight") && says(&h, "Select a mark"));
    kit::click(&mut h, CHECK, ALL, 0);
    assert_eq!(on(&h), ["bleed", "colorBars", "crop", "pageInfo", "registration"]);
    assert!(!picker_disabled(&h, "Weight") && !says(&h, "Select a mark"));
    kit::click(&mut h, CHECK, "Bleed Marks", 0);
    assert_eq!((state(&h), on(&h).len()), (Some(egui::accesskit::Toggled::Mixed), 4));
    kit::click(&mut h, CHECK, ALL, 0);
    assert_eq!((state(&h), on(&h).len()), (Some(egui::accesskit::Toggled::True), 5));
    kit::click(&mut h, CHECK, ALL, 0);
    assert_eq!((state(&h), on(&h).len()), (Some(egui::accesskit::Toggled::False), 0));
}

/// The job's own bleed starts at nothing, not at the document's, which it leaves alone; linked sides change together; the
/// document's slug is `true`, and has no fields until a script gives the job a side of its own.
#[test]
fn a_job_has_a_bleed_and_slug_of_its_own() {
    let mut h = marks_section(true);
    let edges = |h: &egui_kittest::Harness<'_, DesignApp>, key: &str| print_params(kit::draft(h))[key].clone();
    let points = |v: &Value| -> Vec<f64> { v.as_array().unwrap().iter().map(|n| (n.as_f64().unwrap() * 100.0).round() / 100.0).collect() };
    assert_eq!((edges(&h, "bleed"), edges(&h, "slug")), (json!(false), Value::Null));
    kit::click(&mut h, CHECK, "Use Document Bleed Settings", 0);
    assert_eq!(edges(&h, "bleed"), true);
    kit::click(&mut h, CHECK, "Use Document Bleed Settings", 0);
    assert_eq!(edges(&h, "bleed"), false, "the job's own starts at 0");
    // The sides are equal, so they are linked.
    kit::type_and_commit_named_like(&mut h, "Top", 0, "4 mm");
    assert_eq!(points(&edges(&h, "bleed")), [11.34; 4]);
    kit::click(&mut h, kit::TOGGLE, "Make all settings the same", 0);
    kit::type_and_commit_named_like(&mut h, "Inside", 0, "1");
    assert_eq!(points(&edges(&h, "bleed")), [11.34, 11.34, 2.83, 11.34], "a bare number is in the document's unit");
    kit::click(&mut h, kit::TOGGLE, "Make all settings the same", 0);
    assert_eq!(points(&edges(&h, "bleed")), [11.34; 4], "linking takes the top's value");

    kit::click(&mut h, CHECK, "Include Slug Area", 0);
    assert_eq!(edges(&h, "slug"), true);
    let tops = |h: &egui_kittest::Harness<'_, DesignApp>| {
        h.query_all_by_label_contains("Top").filter(|node| kit::FIELD.contains(&node.accesskit_node().role())).count()
    };
    assert_eq!(tops(&h), 1, "the bleed's");
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("slugBottom".into(), json!("20 mm"));
    kit::steps(&mut h, 2);
    assert_eq!(tops(&h), 2, "a slug of the job's own can be changed");
    assert_eq!(points(&edges(&h, "slug")), [28.0, 56.69, 28.0, 28.0]);
    let settings = &h.state().session.active().unwrap().doc.settings;
    assert_eq!((settings.bleed, settings.slug), ([9.0, 9.0, 12.0, 5.0], [28.0; 4]));
}

/// Selects what the `nth` field named like `part` holds and types `text` over it one key at a time.
fn type_by_key(h: &mut egui_kittest::Harness<'_, DesignApp>, part: &str, nth: usize, text: &str) {
    {
        let mut fields = h.query_all_by_label_contains(part).filter(|node| kit::FIELD.contains(&node.accesskit_node().role()));
        fields.nth(nth).unwrap_or_else(|| panic!("no field named like {part:?}")).scroll_to_me();
    }
    kit::steps(h, 2);
    kit::click_named_like(h, kit::FIELD, part, nth);
    kit::key(h, egui::Key::A, egui::Modifiers::COMMAND);
    for key in text.chars() {
        kit::event(h, egui::Event::Text(key.to_string()));
        kit::steps(h, 2);
    }
}

/// Linked sides stay linked through text that is no measure yet, for the bleed and the slug, in Print and in Export PDF. Sides
/// set apart from outside come apart, and stay so through such text.
#[test]
fn linked_sides_stay_together_while_typing() {
    let params = |h: &egui_kittest::Harness<'_, DesignApp>| {
        let mut p = json!({});
        crate::dialogs::marks_bleed::params(kit::draft(h), &mut p);
        p
    };
    for print in [true, false] {
        let mut h = marks_section(true);
        if !print {
            crate::dialogs::cancel(h.state_mut());
            crate::dialogs::open_pdf_export(h.state_mut());
        }
        let d = h.state_mut().ui.dialog.as_mut().unwrap();
        d.fields.insert("bleed".into(), json!(false));
        d.fields.insert("slug".into(), json!(true));
        // The slug has fields once the job has a side of its own.
        d.fields.insert("slugTop".into(), json!("28 pt"));
        kit::steps(&mut h, 3);
        for (nth, group) in [(0, "bleed"), (1, "slug")] {
            type_by_key(&mut h, "Top", nth, "5 mm");
            let sides: Vec<f64> = params(&h)[group].as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
            assert!(sides.len() == 4 && sides.iter().all(|side| (side - 14.173).abs() < 0.001), "{group}, print {print}: {sides:?}");
        }
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("bleedBottom".into(), json!("2 mm"));
        kit::steps(&mut h, 3);
        type_by_key(&mut h, "Top", 0, "7 mm");
        let sides: Vec<i64> = params(&h)["bleed"].as_array().unwrap().iter().map(|n| (n.as_f64().unwrap() / 72.0 * 25.4).round() as i64).collect();
        assert_eq!(sides, [7, 2, 5, 5], "print {print}");
    }
}

/// Include Slug Area ticked on the document's own amounts is the document's slug, however the unit rounds them; an own amount
/// leaves the other sides exactly the document's.
#[test]
fn the_documents_slug_is_known_in_every_unit() {
    let slug = [28.0, 8.504, 14.173_228, 100.0 / 7.0];
    let mut doc = (*kit::app(1, false).session.active().unwrap().doc).clone();
    doc.settings.slug = slug;
    for unit in designcraft_geom::Unit::ALL {
        let mut d = crate::dialogs::Dialog::new("print", json!({"slug": true}));
        d.unit = unit;
        crate::dialogs::marks_bleed::open(&mut d, Some(&doc));
        // The rows put what they show into the draft.
        for (side, points) in ["Top", "Bottom", "Inside", "Outside"].iter().zip(slug) {
            d.fields.insert(format!("slug{side}"), json!(designcraft_geom::format_measure(points, unit)));
        }
        assert_eq!(print_params(&d)["slug"], true, "{unit:?}");
        d.fields.insert("slugTop".into(), json!("90 pt"));
        let own: Vec<f64> = print_params(&d)["slug"].as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
        assert_eq!(own[1..], slug[1..], "{unit:?}");
        assert!((own[0] - 90.0).abs() < 1e-6, "{unit:?}: {own:?}");
    }
}

/// Without a mark, a weight or offset the command doesn't take can't be seen or changed, so it doesn't stand in the way of the
/// job; with one, the dialog says which it is. An export remembered from before the limits is such a case.
#[test]
fn marks_that_are_off_have_no_say() {
    let mut app = kit::app(1, false);
    (app.ui.pdf_export.marks_offset, app.ui.pdf_export.marks_weight) = ("800 pt".into(), "8 pt".into());
    crate::dialogs::open_pdf_export(&mut app);
    for (id, key, value) in [("pdfExport", "", Value::Null), ("print", "marksOffset", json!("800 pt")), ("print", "marksWeight", json!("8 pt"))] {
        if id == "print" {
            crate::dialogs::open_print(&mut app);
            app.ui.dialog.as_mut().unwrap().fields.insert(key.into(), value);
        }
        let mut d = app.ui.dialog.take().unwrap();
        let params = |d: &crate::dialogs::Dialog| {
            let mut p = json!({});
            crate::dialogs::marks_bleed::params(d, &mut p);
            p
        };
        assert_eq!(crate::dialogs::marks_bleed::check(&d), None, "{id} {key}");
        app.session.execute("file.exportPdf", &params(&d)).unwrap();
        d.fields.insert("marksCrop".into(), json!(true));
        let why = crate::dialogs::marks_bleed::check(&d).expect("a mark needs a weight and offset that can print");
        assert!(why.contains("weight") || why.contains("offset"), "{why}");
        assert!(app.session.execute("file.exportPdf", &params(&d)).is_err());
    }
}

/// Amounts out of range keep the dialog open on the section, with the limit in the document's unit; the limit itself is
/// taken, however the unit rounds it.
#[test]
fn marks_and_bleed_out_of_range_are_refused() {
    let mut app = kit::app(1, false);
    app.session
        .edit(|doc, _| {
            doc.settings.horizontal_units = designcraft_geom::Unit::Millimeters;
            Ok(())
        })
        .unwrap();
    let cases = [("marksOffset", "254.1", "254"), ("marksOffset", "-1", "254"), ("bleedTop", "153", "152.4"), ("slugInside", "153", "152.4")];
    for (field, bad, limit) in cases {
        crate::dialogs::open_print(&mut app);
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("marksRegistration".into(), json!(true));
        d.fields.insert("slug".into(), json!(true));
        d.fields.insert(field.into(), json!(limit));
        assert!(super::refusal(d).is_none(), "{field} takes {limit}: {:?}", super::refusal(d).map(|(_, why)| why));
        let accepted = print_params(d);
        d.fields.insert(field.into(), json!(bad));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.s("section"), "marksAndBleed");
        assert!(d.s("status").contains(&format!("{limit} mm")), "{field} {bad}: {}", d.s("status"));
        app.session.execute("file.printSummary", &accepted).unwrap();
    }
}

/// Six pages: 1, 2 and 5 of one size, 3 and 4 of another, 6 of a third.
fn sizes_app() -> DesignApp {
    let mut app = kit::app(6, false);
    app.session
        .edit(|doc, _| {
            for (at, (width, height)) in [(2, (792.0, 1224.0)), (3, (792.0, 1224.0)), (5, (1000.0, 612.0))] {
                let page = &mut std::sync::Arc::make_mut(&mut doc.spreads[at]).pages[0];
                (page.width, page.height) = (width, height);
            }
            Ok(())
        })
        .unwrap();
    app
}

/// Select pages of this size turns the first page of the range into every page of its size, again after another page is
/// typed; pages of several sizes go out as a job each where a script or stored settings ask for it, and then have a box to end it.
#[test]
fn the_range_takes_every_page_of_one_size() {
    let mut app = sizes_app();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    assert!(!kit::shows(&h, "Print each page size as its own job"), "nothing asked for it");
    set(h.state_mut(), "separateSizes", json!(true));
    kit::steps(&mut h, 2);
    for on in [false, true] {
        kit::click(&mut h, CHECK, "Print each page size as its own job", 0);
        assert_eq!(kit::draft(&h).b("separateSizes"), on, "the box stays once it is off");
    }
    kit::click(&mut h, RADIO, "Range:", 0);
    for (typed, selected) in [("1", "1-2, 5"), ("3", "3-4")] {
        kit::type_and_commit_named_like(&mut h, "Pages", 0, typed);
        kit::click(&mut h, BUTTON, "Select pages of this size", 0);
        assert_eq!(kit::draft(&h).s("pages"), selected);
    }
    assert!(says(&h, "2 pages") && says(&h, "Section page numbers"));
    assert!(!kit::shows(&h, "Print each page size as its own job"), "the range has one size");
    set(h.state_mut(), "parentPages", json!(true));
    kit::steps(&mut h, 2);
    let button = h.get_by_role_and_label(Role::Button, "Select pages of this size");
    assert!(button.accesskit_node().is_disabled(), "dimmed with the range, and still there");
    set(h.state_mut(), "parentPages", json!(false));
    // The job asks for it only while its check box is there.
    let app = h.state_mut();
    for (field, value, asked) in [("range", json!("range"), false), ("range", json!("all"), true), ("parentPages", json!(true), false)] {
        set(app, field, value);
        let params = super::job_params(app, app.ui.dialog.as_ref().unwrap());
        assert_eq!(params["separateSizes"] == true, asked, "{field}: {params}");
    }
}

/// A range the engine refuses is said under the field and keeps the dialog open on General without a job.
#[test]
fn a_bad_range_prints_nothing() {
    let mut app = kit::app(6, false);
    crate::dialogs::open_print(&mut app);
    let mut jobs = Vec::new();
    for (range, why) in [("Chap9", "Chap9"), ("5-2", "backwards"), ("1;3", "file.printBooklet"), (",", "names no page")] {
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("range".into(), json!("range"));
        d.fields.insert("pages".into(), json!(range));
        d.fields.insert("section".into(), json!("setup"));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(d.s("section"), "general");
        assert!(d.s("status").contains(why), "{}", d.s("status"));
        let mut job = print_params(d);
        job["pageNumbering"] = json!("section");
        jobs.push((job, d.s("status")));
    }
    assert!(app.session.journal.iter().all(|(command, _)| command != "file.print"), "no job was sent");
    for (job, why) in jobs {
        assert!(app.session.execute("file.print", &job).unwrap_err().to_string().contains(&why), "the command says the same");
    }
    let h = kit::harness(app);
    assert!(says(&h, "Error:"));
}

/// Current Page is the page shown when the dialog opened, by position, and the range has no say in parent pages.
#[test]
fn current_page_and_parent_pages_replace_the_range() {
    let mut app = kit::app(3, false);
    crate::dialogs::open_print(&mut app);
    let current = crate::canvas::current_page(&app).expect("a page is in view");
    let mut h = kit::harness(app);
    kit::click(&mut h, RADIO, &format!("Current Page: {}", current + 1), 0);
    assert_eq!(print_params(kit::draft(&h))["pages"], format!("+{}", current + 1));

    kit::click(&mut h, CHECK, "Print Parent Pages", 0);
    assert!(says(&h, "Range is not used for parent pages"));
    assert!(kit::disabled(&h, RADIO, "Range:", 0));
    let params = print_params(kit::draft(&h));
    assert_eq!((&params["parentPages"], &params["pages"]), (&json!(true), &Value::Null));

    // The guides box stands for what the canvas shows when the job is made: the grid only along with the guides.
    kit::click(&mut h, CHECK, "Print Visible Guides and Baseline Grids", 0);
    let guides = |h: &egui_kittest::Harness<'_, DesignApp>| super::job_params(h.state(), kit::draft(h))["guides"].clone();
    for (rulers, grid) in [(true, false), (true, true), (false, true), (false, false)] {
        h.state_mut().ui.guides = rulers;
        h.state_mut().ui.baseline_grid = grid;
        kit::steps(&mut h, 2);
        assert_eq!(guides(&h), json!({"rulers": rulers, "baselineGrid": rulers && grid}));
        assert_eq!(says(&h, "in the View menu to print them"), !rulers);
    }
    h.state_mut().ui.guides = true;
    h.state_mut().ui.screen_mode = crate::ScreenMode::Preview;
    kit::steps(&mut h, 2);
    assert_eq!(guides(&h), json!({"rulers": false, "baselineGrid": false}));
    assert!(says(&h, "in this screen mode"));
}

/// The stored choice of guides stays through Print and Save, whatever the canvas shows, until its check box changes.
#[test]
fn stored_guides_stay_until_their_box_changes() {
    let mut app = kit::app(1, false);
    let both = json!({"rulers": true, "baselineGrid": true});
    app.run("document.outputSettings", json!({"kind": "print", "settings": {"guides": both}})).unwrap();
    for (rulers, grid) in [(false, false), (false, true), (true, false)] {
        app.ui.guides = rulers;
        app.ui.baseline_grid = grid;
        for print in [false, true] {
            crate::dialogs::open_print(&mut app);
            assert!(app.ui.dialog.as_ref().unwrap().b("guidesOn"));
            if print {
                finish(&mut app, Ok(sent(&json!({})))).unwrap()
            } else {
                save(&mut app).unwrap()
            };
            assert_eq!(stored(&mut app)["guides"], both, "guides {rulers}, grid {grid}, print {print}");
        }
    }
    // The box stands for both kinds: what the canvas shows now is for the job, not for the document.
    for unticked in [Value::Null, json!({"rulers": false, "baselineGrid": false})] {
        for (rulers, grid) in [(false, false), (true, false), (true, true)] {
            app.ui.guides = rulers;
            app.ui.baseline_grid = grid;
            for on in [false, true] {
                crate::dialogs::open_print(&mut app);
                set(&mut app, "guidesOn", json!(on));
                save(&mut app).unwrap();
                assert_eq!(stored(&mut app)["guides"] == both, on, "guides {rulers}, grid {grid}, stored {unticked}");
            }
            store_unchecked(&mut app, &json!({"guides": unticked}));
        }
    }
}

/// A choice for this job alone leaves the document's settings as they are, also those the job has to set aside for it.
#[test]
fn choices_of_one_job_are_not_stored() {
    let mut app = kit::app(4, false);
    let settings = json!({"sequence": "odd", "printBlankPages": false, "guides": {"rulers": true, "baselineGrid": false}});
    app.run("document.outputSettings", json!({"kind": "print", "settings": settings})).unwrap();
    crate::dialogs::open_print(&mut app);
    save(&mut app).unwrap();
    let before = stored(&mut app);
    assert_eq!(before["sequence"], "odd");
    for (field, value) in [
        ("parentPages", json!(true)),
        ("parentPages", json!(["A-Parent"])),
        ("range", json!("current")),
        ("separateSizes", json!(true)),
        ("printer", json!("Office")),
        ("media", json!("A4")),
    ] {
        for print in [false, true] {
            crate::dialogs::open_print(&mut app);
            set(&mut app, field, value.clone());
            let params = super::job_params(&app, app.ui.dialog.as_ref().unwrap());
            assert_eq!(params["sequence"], if field == "parentPages" { "all" } else { "odd" }, "parent pages print all of them");
            if print {
                finish(&mut app, Ok(sent(&json!({})))).unwrap()
            } else {
                save(&mut app).unwrap()
            };
            assert_eq!(stored(&mut app), before, "{field} {value}, print {print}");
        }
    }
}

/// Rows whose value the Summary repeats though it has no effect: one copy is the same collated or not, and the look of marks
/// is nothing without a mark.
const REPEATED: [&str; 4] = ["collate", "marksType", "marksWeight", "marksOffset"];

/// Whatever a dimmed row holds, the job is the same: the Summary, which names every setting in effect, and the sheets.
#[test]
fn a_dimmed_row_never_changes_the_job() {
    use craft_ui::patterns::form_dialogs::{ParamKind, open_fields};
    let mut app = kit::app(2, false);
    app.run("swatch.create", json!({"name": "Gold", "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 10}})).unwrap();
    app.run("frame.create", json!({"rect": [50, 50, 90, 90]})).unwrap();
    app.run("object.fill", json!({"swatch": "Gold"})).unwrap();
    let job = |app: &mut DesignApp, d: &crate::dialogs::Dialog| {
        let params = super::job_params(app, d);
        let [summary, mut layout] = ["file.printSummary", "file.printLayout"].map(|id| app.session.execute(id, &params).map_err(|e| e.to_string()));
        // `position` says there that it has no effect.
        if let Ok(layout) = &mut layout {
            layout["warnings"] = Value::Null;
        }
        (summary.map(|summary| summary["groups"].clone()), layout)
    };
    let without = |(mut summary, layout): (Result<Value, String>, Result<Value, String>), key: &str| {
        for group in summary.iter_mut().filter_map(Value::as_array_mut).flatten().filter(|_| REPEATED.contains(&key)) {
            group["lines"].as_array_mut().unwrap().retain(|line| line["key"] != key);
        }
        (summary, layout)
    };
    let (mut dimmed, mut acts) = (std::collections::BTreeSet::new(), Vec::new());
    for given in [
        json!({}),
        json!({"colorMode": "gray"}),
        json!({"colorMode": "rgb"}),
        json!({"colorMode": "cmyk"}),
        json!({"colorMode": "cmyk", "simulateOverprint": true}),
        json!({"colorMode": "separations"}),
        json!({"colorMode": "separations", "separationsOutput": "proof"}),
        json!({"colorHandling": "printer"}),
        json!({"parentPages": true}),
        json!({"spreads": true}),
        json!({"scaling": "exact"}),
        json!({"tile": "auto", "scaling": "exact", "paperSize": "paper:a5"}),
        json!({"thumbnails": true}),
    ] {
        let d = super::draft(&mut app, given.clone());
        let before = job(&mut app, &d);
        assert!(before.0.is_ok() && before.1.is_ok(), "{given}: {before:?}");
        for section in super::PRINT_SECTIONS {
            let is_dimmed = |app: &mut DesignApp, d: &crate::dialogs::Dialog, key: &str| {
                let rows = (section.rows)(app, d);
                let mut fields = super::host::fields_of(d);
                open_fields(&rows, &mut fields);
                rows.iter().any(|row| row.key == key && !row.enabled(&fields))
            };
            for row in (section.rows)(&mut app, &d) {
                let before = without(before.clone(), &row.key);
                let values = match &row.kind {
                    ParamKind::Bool { .. } => vec![json!(true), json!(false)],
                    ParamKind::Choice { options, .. } | ParamKind::Radio { options, .. } => options.iter().map(|(id, _)| json!(id)).collect(),
                    ParamKind::Number { min, max, .. } => vec![json!(min), json!(max)],
                    ParamKind::Text { .. } => vec![json!("2")],
                    _ => continue,
                };
                for value in values {
                    let mut other = d.clone();
                    other.fields.insert(row.key.clone(), value.clone());
                    if is_dimmed(&mut app, &other, &row.key) {
                        let after = without(job(&mut app, &other), &row.key);
                        if after != before {
                            acts.push(format!("{given}: `{}` at {value}\n  {before:?}\n  {after:?}", row.key));
                        }
                        dimmed.insert(row.key.clone());
                    }
                }
            }
        }
    }
    assert!(acts.is_empty(), "dimmed rows that change the job:\n{}", acts.join("\n"));
    for key in
        ["allSpotsToProcess", "flip", "negative", "plateResolution", "screening", "simulateOverprint", "sequence", "position", "printBlankPages"]
    {
        assert!(dimmed.contains(key), "`{key}` was dimmed somewhere: {dimmed:?}");
    }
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
        "slug" | "nonPrinting" | "allSpotsToProcess" | "negative" | "simulateOverprint" => json!(true),
        "printBlankPages" => json!(false),
        "layers" => json!("all"),
        "guides" => json!({"rulers": true}),
        "inks" => json!([{"ink": "Cyan", "print": false}]),
        "flip" => json!("both"),
        "plateResolution" => json!(1200),
        "separationsOutput" => json!("proof"),
        "paper" => json!({"size": "a5"}),
        "orientation" => json!("landscape"),
        "position" => json!("topLeft"),
        "scale" => json!({"width": 50}),
        "tile" => json!({"mode": "auto"}),
        "thumbnails" => json!({"perSheet": 9}),
        _ => panic!("give `{key}` a good value here"),
    }
}

/// A refusal of the command names its key first, so Print and Done show the section with the row it is about.
#[test]
fn each_refusal_leads_to_the_section_of_its_row() {
    let mut app = kit::app(2, false);
    for (job, section) in [
        (json!({"parentPages": ["Nope"]}), "general"),
        (json!({"layouts": ["flatten"]}), "general"),
        (json!({"layers": "secret"}), "general"),
        (json!({"guides": {"flatten": true}}), "general"),
        (json!({"paper": {"size": "marks"}}), "setup"),
        (json!({"paper": {"size": "a5"}, "tile": {"mode": "auto"}}), "setup"),
        (json!({"thumbnails": {"perSheet": 7}}), "setup"),
        (json!({"slug": "wide"}), "marksAndBleed"),
        (json!({"marks": {"type": "round"}}), "marksAndBleed"),
        (json!({"colorMode": "gray", "flip": "diagonal"}), "output"),
        (json!({"colorMode": "separations", "plateResolution": 600, "inks": [{"ink": "Cyan", "frequency": 400}]}), "output"),
        (json!({"colorMode": "separations", "inks": [{"ink": "Cyan", "angle": "steep"}]}), "output"),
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

/// A stored setting this build refuses goes once any control changes what its group comes out as: its own, one that excludes
/// it, or the one that says whether it applies. Until then it stays.
#[test]
fn a_refused_setting_gives_way_to_every_control_of_its_group() {
    let (alone, gray, rgb) = (json!({}), json!({"colorMode": "gray"}), json!({"colorMode": "rgb"}));
    let (plates, exact) = (json!({"colorMode": "separations"}), json!({"scaling": "exact"}));
    // The setting, what is stored for it and beside it, and the field that changes with its new value.
    for (key, lost, beside, field, value) in [
        ("paper", json!({"size": "foolscap"}), &alone, "paperSize", json!("printer:Own")),
        ("tile", json!({"mode": "spiral"}), &exact, "thumbnails", json!(true)),
        ("inks", json!([{"ink": "Cyan", "density": 2}]), &plates, "inks", json!([{"ink": "Cyan", "print": false}])),
        ("allSpotsToProcess", json!("yes"), &plates, "allSpotsToProcess", json!(true)),
        ("separationsOutput", json!("film"), &alone, "separationsOutput", json!("proof")),
        ("plateResolution", json!(1), &alone, "plateResolution", json!(300)),
        ("flip", json!("diagonal"), &gray, "flip", json!("horizontal")),
        ("flip", json!("diagonal"), &gray, "colorMode", json!("cmyk")),
        ("negative", json!("yes"), &gray, "negative", json!(true)),
        ("simulateOverprint", json!("yes"), &rgb, "simulateOverprint", json!(true)),
    ] {
        let mut app = kit::app(1, false);
        let mut settings = beside.clone();
        settings[key] = lost.clone();
        store_unchecked(&mut app, &settings);
        crate::dialogs::open_print(&mut app);
        let said = app.ui.dialog.as_ref().unwrap().s(NOTICE);
        assert!(said.contains(key), "{key} is named: {said}");
        set(&mut app, "copies", json!(5));
        save(&mut app).unwrap();
        let kept = stored(&mut app);
        assert_eq!((&kept["copies"], &kept[key]), (&json!(5), &lost), "{key} stays as stored");

        crate::dialogs::open_print(&mut app);
        set(&mut app, field, value);
        save(&mut app).unwrap();
        assert_ne!(stored(&mut app)[key], lost, "{key} gives way to {field}");
    }
}

/// Every setting a document keeps is in one group, so none is forgotten when the settings are stored.
#[test]
fn every_stored_setting_is_in_one_group() {
    for key in designcraft_engine::cmd::print_stored_keys() {
        assert_eq!(super::settings::GROUPS.iter().flat_map(|group| group.iter()).filter(|other| *other == key).count(), 1, "{key}");
    }
}

/// The settings that decide together what the colors print as.
const COLOR: [&str; 12] = [
    "colorMode",
    "grayscale",
    "output",
    "colorManagement",
    "textAsBlack",
    "inks",
    "allSpotsToProcess",
    "flip",
    "negative",
    "plateResolution",
    "separationsOutput",
    "simulateOverprint",
];

/// A field that changes what the draft writes for the group of `key`, with values to try; none for a setting without a
/// control.
fn edits(key: &str) -> Option<(&'static str, [Value; 2])> {
    let on_off = [json!(true), json!(false)];
    Some(match key {
        key if COLOR.contains(&key) => ("colorMode", [json!("rgb"), json!("gray")]),
        "spreads" | "sequence" => ("spreads", on_off),
        "bleed" => ("bleed", on_off),
        "marks" => ("marksPageInfo", on_off),
        "standard" => ("standard", [json!("x1a"), json!("none")]),
        "compressImages" => ("compressImages", on_off),
        "flatten" => ("flatten", [json!("low"), json!("")]),
        "copies" => ("copies", [json!(7), json!(8)]),
        "collate" => ("collate", on_off),
        "duplex" => ("duplex", [json!("shortEdge"), json!("off")]),
        "scaling" | "scale" => ("scaling", [json!("exact"), json!("shrinkToFit")]),
        "tile" => ("tile", [json!("auto"), json!("off")]),
        "thumbnails" => ("thumbnails", on_off),
        "paper" => ("paperSize", [json!("paper:a5"), json!("paper:a4")]),
        "orientation" => ("orientation", [json!("portrait"), json!("auto")]),
        "position" => ("position", [json!("topLeft"), json!("center")]),
        "slug" => ("slug", on_off),
        "layers" => ("layers", [json!("all"), json!("visible")]),
        "nonPrinting" => ("nonPrinting", on_off),
        "printBlankPages" => ("printBlankPages", on_off),
        "guides" => ("guidesOn", on_off),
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
    for group in [&COLOR[..], &["spreads", "sequence"], &["scaling", "scale", "tile", "thumbnails"]] {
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
        let mut settings = json!({ key: good(key) });
        match key {
            // They apply to some color modes, and to pages with a scale of their own.
            "flip" | "negative" | "simulateOverprint" => settings["colorMode"] = json!("gray"),
            "tile" => settings["scaling"] = json!("exact"),
            _ => {}
        }
        add(key, settings, &[]);
        add(key, json!({ key: null }), &[]);
        // Off, or its value for none; for the others it is a value of the wrong type.
        let takes_false = good(key).is_boolean() || matches!(key, "standard" | "flatten" | "marks" | "guides");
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
    add("colorMode", json!({"colorMode": "separations", "output": to_srgb}), &["output"]);
    add("inks", json!({"colorMode": "separations", "inks": [{"ink": "Cyan", "frequency": 85}, {"ink": "Black"}]}), &[]);
    add("scaling", json!({"scaling": "shrinkToFit", "scale": {"width": 50}}), &["scaling"]);
    add("thumbnails", json!({"scale": {"width": 50}, "thumbnails": {"perSheet": 4}}), &["scale"]);
    add("thumbnails", json!({"scaling": "exact", "tile": {"mode": "auto"}, "thumbnails": {"perSheet": 4}}), &["scaling", "tile"]);
    let own_paper = Variant {
        key: "paper",
        settings: json!({"paper": {"size": "a5"}}),
        named: Vec::new(),
        edit: Some(("paperSize", [json!("printer:Own"), json!("printer:Other")])),
    };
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
    out.extend([own_paper, beside, thinner]);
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
                let of_group = |app: &DesignApp| {
                    let d = app.ui.dialog.as_ref().unwrap();
                    let params = to_store(d, &print_params(d));
                    group
                        .iter()
                        .filter(|key| !params[**key].is_null())
                        .map(|key| ((*key).to_owned(), params[*key].clone()))
                        .collect::<serde_json::Map<_, _>>()
                };
                let opened = app.ui.dialog.as_ref().unwrap().clone();
                let before = of_group(app);
                let said = opened.s(NOTICE);
                for key in settings.as_object().unwrap().keys() {
                    assert_eq!(said.contains(&format!("`{key}` (")), named.contains(&key.as_str()), "{context}: `{key}` in {said}");
                }
                if edit != Edit::Another {
                    set(app, field, values[0].clone());
                    if of_group(app) == before {
                        set(app, field, values[1].clone());
                    }
                    assert_ne!(of_group(app), before, "{context}: an edit");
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
                let draft = of_group(app);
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
        (json!({"colorMode": "separations", "output": to_srgb}), "output", "colorMode", json!("unchanged"), ""),
        (json!({"scale": {"width": 50}, "thumbnails": {"perSheet": 4}}), "scale", "thumbnails", json!(false), ""),
    ] {
        let mut app = kit::app(3, false);
        store_unchecked(&mut app, &settings);
        crate::dialogs::open_print(&mut app);
        let notice = app.ui.dialog.as_ref().unwrap().s(NOTICE);
        assert!(notice.contains(&format!("`{named}` (contradicts")), "{notice}");
        set(&mut app, field, value);
        let left = |settings: &Value| settings.get(named).filter(|v| !v.is_null()).map_or(json!(""), Value::clone);
        assert_eq!(left(&print_params(app.ui.dialog.as_ref().unwrap())), partner);
        save(&mut app).unwrap();
        assert_eq!(left(&stored(&mut app)), partner);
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
        // A default the job leaves out, and other ways to write what the dialog shows.
        json!({"layers": "visiblePrintable", "nonPrinting": false, "printBlankPages": true, "guides": false}),
        json!({"guides": true}),
        json!({"orientation": "auto", "position": "center", "paper": {"size": "default"}}),
        json!({"paper": {"size": "custom", "width": "auto", "height": 500, "offset": 0, "gap": 0, "transverse": false}}),
        json!({"scale": {"width": 100}}),
        json!({"scaling": "exact", "tile": {"mode": "manual", "overlap": 5}}),
        json!({"scaling": "exact", "tile": {"mode": "autoJustified"}}),
        json!({"tile": {"mode": "off"}}),
        json!({"bleed": 9, "slug": false}),
        json!({"bleed": [0, 0, 0, 0], "slug": 0}),
        json!({"slug": 12}),
        json!({"marks": {"registration": true, "type": "default"}}),
        json!({"flip": "none", "negative": false, "simulateOverprint": false, "inks": []}),
        json!({"colorMode": "gray", "inks": [{"ink": "Black"}, {"ink": "Cyan", "angle": 15.5, "print": null}]}),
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
    let later = json!({"marks": {"crop": true, "fold": true}, "bleed": {"top": 9}, "pageNumbering": "section", "printer": "Press"});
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
    assert_eq!((&kept["marks"]["crop"], &kept["marks"]["pageInfo"], kept["marks"].get("fold")), (&json!(true), &json!(true), None));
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
    let fit = h.query_all_by_label_contains("Scale To Fit").find(|node| node.accesskit_node().role() == Role::RadioButton);
    assert_eq!(fit.expect("the option").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    go(&mut h, "Marks and Bleed");
    shows(&h, "Weight", "0.5 pt");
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
    assert_eq!(print_params(kit::draft(&h))["media"], "A4");
    assert!(kit::picker_shows(&h, "Paper Size", "Printer: A4") && says(&h, "paper sizes could not be read"));
    let letter = |_: &str| {
        let mut papers = super::super::print_controls::Papers::default();
        papers.add("Letter", (612.0, 792.0));
        Some(papers)
    };
    h.state_mut().print_dialog.spooler = super::super::print_controls::Spooler { papers: letter, ..spooler(two_printers) };
    kit::click(&mut h, BUTTON, "Retry", 0);
    kit::steps(&mut h, 2);
    let d = kit::draft(&h);
    assert_eq!(print_params(d)["media"], Value::Null);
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

/// Every section is shown in a window of one size, also when the section's own rows change, and Print opens on the list of
/// printers.
#[test]
fn the_window_keeps_its_size_and_opens_on_the_printers() {
    let mut app = kit::app(3, true);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    let focused = h.query_all_by_label_contains("Printer").find(|node| node.accesskit_node().is_focused());
    assert_eq!(focused.map(|node| node.accesskit_node().role()), Some(Role::ComboBox));
    let size = |h: &egui_kittest::Harness<'_, DesignApp>| h.get_by_role_and_label(Role::Dialog, "Print").rect();
    let opened = size(&h);
    assert!(opened.width() > 600.0 && opened.height() > 700.0, "{opened:?}");
    for name in ["Setup", "Marks and Bleed", "Output", "Graphics", "Color Management", "Advanced", "Summary", "General"] {
        go(&mut h, name);
        assert_eq!(size(&h), opened, "{name}");
        let foot = h.get_by_role_and_label(Role::Button, "Done").rect();
        assert!(opened.contains_rect(foot), "{name}: {foot:?} in {opened:?}");
    }
    for (key, value) in [("section", json!("output")), ("colorMode", json!("separations")), ("section", json!("setup")), ("tile", json!("manual"))] {
        h.state_mut().ui.dialog.as_mut().unwrap().set_field(key, value);
        kit::steps(&mut h, 3);
        assert_eq!(size(&h), opened, "{key}");
    }
}

/// Confirming settles a draft the way showing it does: whatever form the control channel gives a setting in, or when it takes
/// it away, the job is the same whether the dialog was shown between the change and the confirmation or not. Every row of
/// every section, each from the first of `drafts` in which it can be used and from those that set it.
#[test]
fn a_draft_confirmed_unshown_is_settled_as_a_shown_one() {
    let drafts = [
        json!({}),
        json!({"range": "range", "pages": "1-2", "paperSize": "custom", "paperWidth": "500", "paperHeight": "700", "scaling": "exact", "tile": "auto", "colorMode": "cmyk", "copies": "3"}),
        json!({"range": "layouts", "scaling": "exact", "tile": "manual", "asBitmap": true, "colorMode": "rgb", "standard": "x4"}),
        json!({"spreads": true, "thumbnails": true, "colorMode": "cmyk", "colorHandling": "printer", "bleed": false}),
        json!({"colorMode": "separations", "screening": "60/600"}),
        json!({"colorMode": "separations", "separationsOutput": "proof", "marksCrop": true, "scaling": "exact", "paperSize": "custom", "paperWidth": "500", "paperHeight": "700"}),
    ];
    let values = [Value::Null, json!(false), json!(true), json!(""), json!(2), json!("no such value")];
    // Refused for its marks alone, so that no job goes to a printer. A mark of its own counts over `marks`, so the offset alone
    // refuses that one, and only while it is on.
    let refusing = |key: &str| if key == "marks" { &["marksOffset"][..] } else { &["marksCrop", "marksOffset"][..] };
    let refused = |field: &str| if field == "marksCrop" { json!(true) } else { json!("far") };
    let opened = |given: &Value| {
        let mut app = kit::app(3, true);
        crate::dialogs::open_print(&mut app);
        for (key, value) in given.as_object().unwrap() {
            set(&mut app, key, value.clone());
        }
        let mut h = kit::harness(app);
        kit::steps(&mut h, 3);
        h
    };

    let mut seen = std::collections::BTreeSet::from(["marksCrop".to_owned(), "marksOffset".to_owned()]);
    let (mut rows, mut all) = (Vec::<(&Value, String)>::new(), std::collections::BTreeSet::new());
    for given in &drafts {
        let mut h = opened(given);
        let start = kit::draft(&h).clone();
        let (own, fields) = (given.as_object().unwrap(), super::host::fields_of(&start));
        let mut keys: Vec<String> = vec!["inks".into(), "tile".into(), "marks".into()];
        keys.extend(own.keys().cloned());
        for section in super::PRINT_SECTIONS.iter() {
            let mut shown = (section.rows)(h.state_mut(), &start);
            shown.retain(|row| !row.key.starts_with("section:") && !row.key.ends_with("Note"));
            all.extend(shown.iter().map(|row| row.key.clone()));
            keys.extend(shown.into_iter().filter(|row| row.enabled(&fields) && !own.contains_key(&row.key)).map(|row| row.key.clone()));
        }
        // What the draft itself sets is tried again: its value may have set others.
        keys.retain(|key| super::field_refusal("print", [key]).is_none() && (seen.insert(key.clone()) || own.contains_key(key)));
        rows.extend(keys.into_iter().map(|key| (given, key)));
    }
    let untried: Vec<_> = all.iter().filter(|key| super::field_refusal("print", [key]).is_none() && !seen.contains(*key)).collect();
    assert!(untried.is_empty(), "rows no draft can use: {untried:?}");

    let tried = |given: &Value, keys: &[&str]| {
        let mut h = opened(given);
        let start = kit::draft(&h).clone();
        let mut missed = Vec::new();
        for key in keys {
            for value in values.iter().filter(|value| *key != "marks" || **value == true) {
                let mut confirmed = |shown: bool| {
                    h.state_mut().ui.dialog = Some(start.clone());
                    set(h.state_mut(), key, value.clone());
                    if shown {
                        kit::steps(&mut h, 2);
                    }
                    for field in refusing(key) {
                        set(h.state_mut(), field, refused(field));
                    }
                    let why = crate::dialogs::confirm(h.state_mut()).unwrap_err();
                    (print_params(kit::draft(&h)), why)
                };
                let (at_once, shown) = (confirmed(false), confirmed(true));
                if at_once != shown {
                    missed.push(format!("{given}, {key} = {value}: {at_once:?} / {shown:?}"));
                }
            }
        }
        missed
    };
    // The rows a draft shows first, a few to a thread.
    let mut parts: Vec<(&Value, Vec<&str>)> = Vec::new();
    for (given, key) in &rows {
        match parts.last_mut() {
            Some((of, keys)) if std::ptr::eq(*of, *given) && keys.len() < 12 => keys.push(key),
            _ => parts.push((given, vec![key])),
        }
    }
    let missed: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = parts.iter().map(|(given, keys)| scope.spawn(|| tried(given, keys))).collect();
        threads.into_iter().flat_map(|thread| thread.join().unwrap()).collect()
    });
    assert!(missed.is_empty(), "{} of them: {missed:#?}", missed.len());
}

/// A row whose value Print refuses says why in sight, once, by the name it has there, and has the keyboard, wherever in the section it
/// stands.
#[test]
fn a_refused_row_says_why_and_takes_the_keyboard() {
    let mut missed = Vec::new();
    for (fields, label) in [
        (json!({"range": "range", "pages": "9-7x"}), "Pages"),
        (json!({"copies": 0}), "Copies"),
        (json!({"paperSize": "custom", "paperWidth": "wide"}), "Width"),
        (json!({"scaling": "exact", "tile": "auto", "overlap": "much"}), "Overlap"),
        (json!({"scaling": "exact", "scaleWidth": 5000}), "Width"),
        (json!({"marksCrop": true, "marksOffset": "far"}), "Offset"),
        (json!({"colorMode": "cmyk", "printerProfile": "No such profile"}), "Printer Profile"),
        (json!({"colorMode": "rgb", "standard": "x4"}), "Color"),
        (json!({"colorMode": "separations", "thumbnails": true}), "Thumbnails"),
        (json!({"colorMode": "separations", "asBitmap": true}), "Print as Bitmap"),
        // No control of the ink list takes the keyboard.
        (json!({"colorMode": "separations", "inks": [{"ink": "Cyan", "print": false}, {"ink": "Cyan", "print": true}]}), "Inks"),
    ] {
        let mut app = kit::app(3, false);
        app.ui.dialog = Some(super::draft(&mut app, fields.clone()));
        let mut h = kit::harness(app);
        kit::click(&mut h, BUTTON, "Print", 0);
        kit::steps(&mut h, 3);
        let why = kit::draft(&h).s("status");
        assert!(!why.is_empty(), "{fields}");
        let focused = h.query_all(egui_kittest::kittest::By::new()).find(|node| node.accesskit_node().is_focused());
        let name = focused.map(|node| node.accesskit_node().label().unwrap_or_default());
        if label != "Inks" && !name.as_ref().is_some_and(|name| name.contains(label)) {
            missed.push(format!("{fields}: {name:?} has the keyboard, not {label}: {why}"));
        }
        // On the screen, not only for a screen reader.
        let named = ["thumbnails", "asBitmap", "inks"].iter().fold(why.clone(), |why, key| why.replace(&format!("`{key}`"), label));
        // The preview, under the list of sections, has the reason in place of a sheet that can't be laid out.
        let list = h.query_all_by_label("Summary").next().unwrap().rect();
        let in_preview = |node: &egui_kittest::Node<'_>| node.rect().top() > list.bottom() && node.rect().left() < list.right();
        let says = |node: &egui_kittest::Node<'_>| {
            let said = node.accesskit_node();
            let text = [said.label(), said.value()].into_iter().flatten().any(|said| said.contains(&named));
            text && said.live() == Live::Off && said.bounding_box().is_some() && !in_preview(node)
        };
        assert_eq!(h.query_all(egui_kittest::kittest::By::new()).filter(says).count(), 1, "{fields}: {named}");
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// A number typed out of its row's range never goes out as the nearest one in it: Print and Done, by Enter or by a click, stay
/// on the row and say its range, once for each such row. A row that was put right, changed or turned off since doesn't count.
#[test]
fn a_number_typed_out_of_range_is_refused() {
    let press = |h: &mut egui_kittest::Harness<'_, DesignApp>, key: egui::Key| {
        kit::key(h, key, egui::Modifiers::NONE);
        kit::steps(h, 2);
    };
    let focused = |h: &egui_kittest::Harness<'_, DesignApp>, name: &str| {
        h.query_by(|node| node.is_focused() && node.label().is_some_and(|label| label.contains(name))).is_some()
    };
    let submitted = |h: &egui_kittest::Harness<'_, DesignApp>| kit::journal(h, "file.print").len();
    // The first Width and Height of Setup are the paper's.
    let rows = [
        (json!({}), "General", "Copies", 0, "0", "from 1 to 999"),
        (json!({"copies": 5}), "General", "Copies", 0, "1000", "from 1 to 999"),
        (json!({"scaling": "exact", "constrain": false}), "Setup", "Width", 1, "5000", "from 1 to 1000"),
        // Both sides are at the end of their range, which is the same: the one typed in is refused.
        (json!({"scaling": "exact", "constrain": false, "scaleWidth": 1000, "scaleHeight": 1000}), "Setup", "Height", 1, "5000", "from 1 to 1000"),
        (json!({"asBitmap": true}), "Advanced", "Resolution", 0, "1", "from 72 to 1200"),
        (json!({"colorMode": "separations"}), "Output", "Resolution", 0, "1", "from 150 to 2400"),
    ];
    for (fields, section, name, nth, typed, range) in rows {
        for answer in ["Enter", "Print", "Done"] {
            let case = format!("{name} {typed} in {section}, {answer}");
            let mut app = kit::app(1, false);
            app.ui.dialog = Some(super::draft(&mut app, fields.clone()));
            let mut h = kit::harness(app);
            go(&mut h, section);
            type_by_key(&mut h, name, nth, typed);
            match answer {
                "Enter" => press(&mut h, egui::Key::Enter),
                button => kit::click(&mut h, BUTTON, button, 0),
            }
            kit::steps(&mut h, 4);
            assert_eq!(submitted(&h), 0, "{case}: nothing is printed");
            assert!(stored(h.state_mut()).is_null(), "{case}: nothing is kept");
            let why = kit::draft(&h).s("status");
            assert!(why.contains(range), "{case}: {why:?}");
            assert!(focused(&h, name), "{case}: the row has the keyboard");
            assert!(says(&h, &format!("Error: {name}")), "{case}: the row is named: {why:?}");
        }
    }

    // Done stands for both answers here: Print would hand a job to the system.
    let refused = |h: &mut egui_kittest::Harness<'_, DesignApp>| {
        kit::click(h, BUTTON, "Done", 0);
        kit::steps(h, 2);
        let open = h.state().ui.dialog.is_some();
        assert_eq!(open, stored(h.state_mut()).is_null(), "it stays open or keeps the settings");
        open.then(|| kit::draft(h).s("status"))
    };
    let opened = |fields: Value| {
        let mut app = kit::app(1, false);
        app.ui.dialog = Some(super::draft(&mut app, fields));
        kit::harness(app)
    };
    let scaled = || json!({"scaling": "exact", "constrain": false});

    // Said once: the next answer takes the number the row shows.
    let mut h = opened(json!({}));
    type_by_key(&mut h, "Copies", 0, "0");
    press(&mut h, egui::Key::Tab);
    assert!(refused(&mut h).is_some_and(|why| why.contains("copies")));
    assert_eq!(refused(&mut h), None);
    assert_eq!(stored(h.state_mut())["copies"], 1);

    // Typed again, with the number the row has already.
    let mut h = opened(json!({}));
    type_by_key(&mut h, "Copies", 0, "0");
    press(&mut h, egui::Key::Tab);
    type_by_key(&mut h, "Copies", 0, "1");
    assert_eq!(refused(&mut h), None);

    // Two rows: the first still counts after the second was put right.
    let mut h = opened(scaled());
    type_by_key(&mut h, "Copies", 0, "0");
    go(&mut h, "Setup");
    type_by_key(&mut h, "Width", 1, "5000");
    press(&mut h, egui::Key::Tab);
    type_by_key(&mut h, "Width", 1, "80");
    assert!(refused(&mut h).is_some_and(|why| why.contains("copies")));
    assert_eq!(refused(&mut h), None);

    // Two rows that both wait: each is refused in its turn.
    let mut h = opened(scaled());
    type_by_key(&mut h, "Copies", 0, "0");
    go(&mut h, "Setup");
    type_by_key(&mut h, "Width", 1, "5000");
    press(&mut h, egui::Key::Tab);
    assert!(refused(&mut h).is_some_and(|why| why.contains("copies")));
    assert!(refused(&mut h).is_some_and(|why| why.contains("scaleWidth")));
    assert_eq!(refused(&mut h), None);

    // The keyboard goes to the other row of the range from outside, as a screen reader moves it.
    let mut h = opened(scaled());
    go(&mut h, "Setup");
    type_by_key(&mut h, "Width", 1, "5000");
    let mut heights = h.query_all_by_label_contains("Height").filter(|node| kit::FIELD.contains(&node.accesskit_node().role()));
    heights.nth(1).unwrap().focus();
    drop(heights);
    kit::steps(&mut h, 3);
    assert!(refused(&mut h).is_some_and(|why| why.contains("scaleWidth")));

    // On the way through the Ink Manager.
    let mut h = opened(json!({"colorMode": "separations"}));
    go(&mut h, "Output");
    type_by_key(&mut h, "Resolution", 0, "1");
    kit::click(&mut h, BUTTON, "Ink Manager…", 0);
    kit::steps(&mut h, 2);
    assert_ne!(h.state().ui.dialog.as_ref().unwrap().id, super::ID);
    kit::click(&mut h, BUTTON, "Cancel", 0);
    kit::steps(&mut h, 3);
    assert!(refused(&mut h).is_some_and(|why| why.contains("plateResolution")));

    // Left for the row before it, which has the same range.
    let mut h = opened(scaled());
    go(&mut h, "Setup");
    type_by_key(&mut h, "Height", 1, "5000");
    kit::key(&mut h, egui::Key::Tab, egui::Modifiers::SHIFT);
    assert!(refused(&mut h).is_some_and(|why| why.contains("scaleHeight")));

    // A row that is off has no say.
    let mut h = opened(json!({"asBitmap": true}));
    go(&mut h, "Advanced");
    type_by_key(&mut h, "Resolution", 0, "1");
    kit::click(&mut h, CHECK, "Print as Bitmap", 0);
    assert_eq!(refused(&mut h), None);

    // The value changed without the row.
    let mut h = opened(json!({"colorMode": "separations"}));
    go(&mut h, "Output");
    type_by_key(&mut h, "Resolution", 0, "1");
    press(&mut h, egui::Key::Tab);
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("plateResolution".into(), json!(1200));
    kit::steps(&mut h, 2);
    assert_eq!(refused(&mut h), None);
}
