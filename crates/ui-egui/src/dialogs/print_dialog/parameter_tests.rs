//! What scripts, agents and the command line print with: each parameter, on every route that takes it, counts.

use super::super::table_layout_kit as kit;
use super::print_params;
use crate::DesignApp;
use crate::control::{ControlRequest, Outcome, handle};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// How the answer of `file.print` tells that it read a parameter.
enum Shows {
    /// It isn't the answer without the parameter.
    Answer,
    /// Only by refusing this other value of it by name.
    Refusal(Value),
    /// By refusing it for what this machine lacks, in these words.
    Machine(&'static str),
    /// Not at all: a print writes no file.
    Nothing,
}

/// A booklet's parameters about its sheets: the key, a value and what the value needs beside it.
fn sheet_params() -> Vec<(&'static str, Value, Value)> {
    vec![
        ("type", json!("twoUpConsecutive"), json!({})),
        ("type", json!("twoUp"), json!({})),
        ("spaceBetween", json!(18.0), json!({"type": "twoUp"})),
        ("paper", json!("A3"), json!({})),
        ("paper", json!([900.0, 700.0]), json!({})),
        ("orientation", json!("portrait"), json!({"paper": "A3"})),
    ]
}

/// A booklet's parameters about its print job.
fn job_params() -> Vec<(&'static str, Value)> {
    let mut params = vec![
        ("printer", json!("Lab")),
        ("copies", json!(3)),
        ("collate", json!(false)),
        ("duplex", json!("longEdge")),
        ("scaling", json!("exact")),
        ("grayscale", json!(true)),
    ];
    if cfg!(unix) {
        params.push(("driverOptions", json!({"InputSlot": "Tray2"})));
    }
    params
}

fn call(app: &mut DesignApp, method: &str, params: Value) -> Result<Value, String> {
    let (request, _) = ControlRequest::new(method, params);
    let Outcome::Done(answer) = handle(app, &egui::Context::default(), &request) else { panic!("{method} answers with a screenshot") };
    if answer["ok"] == true { Ok(answer["result"].clone()) } else { Err(answer["error"].to_string()) }
}

/// The command `id`, as a client outside the app runs it.
fn run(app: &mut DesignApp, id: &str, params: &Value) -> Result<Value, String> {
    let mut answer = call(app, "engine.execute", json!({"command": id, "params": params}))?;
    // The file has the time in it.
    if let Some(answer) = answer.as_object_mut() {
        answer.remove("base64");
    }
    Ok(answer)
}

fn with(params: &Value, more: &Value) -> Value {
    let mut all = params.clone();
    all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    all
}

/// The size of each page in the PDF at `path`, which goes.
fn page_sizes(path: &std::path::Path) -> Vec<String> {
    let pdf = std::fs::read(path).unwrap();
    std::fs::remove_file(path).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    let sizes: Vec<String> = text.split("/MediaBox").skip(1).map(|rest| rest.split(']').next().unwrap_or_default().to_owned()).collect();
    assert!(!sizes.is_empty());
    sizes
}

/// Five facing pages with a bleed: roman page numbers, and a text, a picture and transparency on the first page.
fn document() -> DesignApp {
    let mut app = kit::app(1, false);
    app.run("file.new", json!({"pages": 5, "facingPages": true, "bleed": 9})).unwrap();
    app.run("layout.section", json!({"page": 1, "startNumber": 1, "style": "lowerRoman"})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Printed"})).unwrap();
    let picture = app.run("frame.create", json!({"rect": [72, 220, 172, 320], "content": "graphic"})).unwrap()["id"].clone();
    let file = designcraft_engine::cmd::base64_encode(&bitmap());
    app.run("file.place", json!({"base64": file, "name": "picture.bmp", "frame": picture})).unwrap();
    let clear = app.run("frame.create", json!({"rect": [120, 120, 260, 260]})).unwrap()["id"].clone();
    app.run("object.fill", json!({"ids": [clear], "swatch": "[Black]"})).unwrap();
    app.run("object.opacity", json!({"ids": [clear], "opacity": 0.5})).unwrap();
    app
}

/// A 24-bit BMP of 64 × 64 pixels in many colors.
fn bitmap() -> Vec<u8> {
    let side = 64u32;
    let size = side * side * 3;
    let mut out = b"BM".to_vec();
    for v in [54 + size, 0, 54, 40, side, side] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1u16, 24].iter().flat_map(|v| v.to_le_bytes()));
    for v in [0, size, 2835, 2835, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    out.extend((0..size).map(|i| (i * 37 % 251) as u8));
    out
}

/// `file.print`, with the PDF settings it takes from `file.exportPdf`.
fn check_print(app: &mut DesignApp, wrong: &mut Vec<String>) {
    use Shows::{Answer, Machine, Nothing, Refusal};
    let none = || json!({});
    app.run("document.outputSettings", json!({"kind": "print", "settings": {"copies": 4}})).unwrap();
    let srgb = json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB});
    let own = app.session.active().unwrap().doc.layouts()[0].name.clone();
    let mut params = vec![
        ("printer", json!("Lab"), none(), Answer),
        ("copies", json!(3), none(), Answer),
        ("collate", json!(false), none(), Answer),
        ("duplex", json!("shortEdge"), none(), Answer),
        ("scaling", json!("exact"), none(), Answer),
        ("grayscale", json!(true), none(), Answer),
        ("media", json!("A4"), none(), Machine("paper")),
        ("sequence", json!("odd"), none(), Answer),
        ("reverseOrder", json!(true), none(), Refusal(json!("yes"))),
        ("driverOptions", json!({"InputSlot": "Tray2"}), none(), if cfg!(unix) { Answer } else { Machine("PPD") }),
        ("pages", json!("1-2"), none(), Answer),
        ("pageNumbering", json!("section"), json!({"pages": "ii"}), Answer),
        ("preset", json!("PDF/X-4"), none(), Answer),
        ("useDocumentSettings", json!(true), none(), Answer),
        ("flatten", json!("medium"), none(), Answer),
        ("spreads", json!(true), none(), Answer),
        ("fullScreen", json!(true), none(), Answer),
        ("bookmarksPanel", json!(true), none(), Answer),
        ("pageLayout", json!("twoUp"), none(), Answer),
        ("view", json!("fitPage"), none(), Answer),
        ("advanceSeconds", json!(2), none(), Answer),
        ("bleed", json!(true), none(), Answer),
        ("marks", json!(true), none(), Answer),
        ("marks", json!({"crop": true, "weight": 1, "offset": 9}), none(), Answer),
        ("standard", json!("x4"), none(), Answer),
        ("compressImages", json!(true), none(), Answer),
        ("compression", json!({"compressText": false}), none(), Answer),
        ("output", json!({"conversion": "none"}), none(), Answer),
        ("tagged", json!(true), none(), Answer),
        ("title", json!("A title"), none(), Answer),
        ("author", json!("A name"), none(), Answer),
        ("created", json!(1), none(), Refusal(json!("now"))),
        ("path", json!("printed.pdf"), none(), Nothing),
    ];
    let mut answers = BTreeMap::new();
    let mut check = |app: &mut DesignApp, params: Vec<(&str, Value, Value, Shows)>| {
        for (key, value, beside, shows) in params {
            // With `dryRun` nothing is sent. In sRGB the file has no CMYK profile, which takes the most time to write.
            let base = with(&json!({"printer": "Office", "created": 0, "output": srgb, "dryRun": true}), &beside);
            let without = answers.entry(base.to_string()).or_insert_with(|| run(app, "file.print", &base)).clone();
            let answer = run(app, "file.print", &with(&base, &json!({ key: value })));
            let sent = answer.as_ref().is_ok_and(|answer| answer["submissions"] != json!([]));
            let counts = match &shows {
                Answer => answer.is_ok() && answer != without,
                Nothing => answer.is_ok() && answer == without,
                Refusal(other) => {
                    let refused = run(app, "file.print", &with(&base, &json!({ key: other })));
                    answer.is_ok() && refused.is_err_and(|why| why.contains(&format!("`{key}`")) && !why.contains("unknown parameter"))
                }
                Machine(words) => answer.as_ref().is_err_and(|why| why.contains(words) && !why.contains("unknown parameter")),
            };
            if sent || !counts {
                wrong.push(format!("file.print {key} {value}: {answer:?}"));
            }
        }
    };
    check(app, std::mem::take(&mut params));
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    params.push(("layouts", json!(["Wide"]), none(), Answer));
    params.push(("separateJobs", json!(true), json!({"layouts": [own, "Wide"]}), Answer));
    check(app, params);
}

/// `file.printBooklet` and the window's `app.printBooklet`: to a file, to a printer, and in the dialog.
fn check_booklet(app: &mut DesignApp, wrong: &mut Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("booklet.pdf");
    let to_file = json!({"path": file});
    let to_printer = json!({"print": true, "printer": "Office", "dryRun": true});
    let (_, _, _, help) = crate::menus::UI_COMMANDS.iter().find(|(id, ..)| *id == "app.printBooklet").unwrap();
    let mut documented = with(&to_file, &to_printer);

    let ask = |app: &mut DesignApp, id: &str, params: &Value| {
        let answer = run(app, id, params)?;
        Ok::<_, String>(if params["path"].is_null() { answer } else { json!(page_sizes(&file)) })
    };
    let mut answers = BTreeMap::new();
    let mut check = |app: &mut DesignApp, id: &str, key: &str, value: &Value, base: Value| {
        let without = answers.entry(format!("{id} {base}")).or_insert_with(|| ask(app, id, &base));
        let answer = ask(app, id, &with(&base, &json!({ key: value })));
        if answer.is_err() || answer == *without {
            wrong.push(format!("{id} {key} {value} beside {base}: {answer:?}"));
        }
    };
    let mut in_dialog = Vec::new();
    for (key, value, beside) in sheet_params() {
        documented[key] = value.clone();
        check(app, "file.printBooklet", key, &value, beside.clone());
        check(app, "app.printBooklet", key, &value, with(&beside, &to_file));
        check(app, "app.printBooklet", key, &value, with(&beside, &to_printer));
        let expected = if value == "twoUp" { json!("twoUpConsecutive") } else { value.clone() };
        let answer = run(app, "app.printBooklet", &with(&beside, &json!({ key: value })));
        let sent = app.ui.dialog.take().map(|d| crate::dialogs::print_booklet_params(&d));
        if answer.is_err() || !sent.as_ref().is_some_and(|sent| sent.as_ref().is_ok_and(|sent| sent[key] == expected)) {
            in_dialog.push(format!("app.printBooklet in the dialog, {key} {value}: {answer:?} {sent:?}"));
        }
    }

    check(app, "file.printBooklet", "path", &to_file["path"], json!({}));
    for (key, value) in job_params() {
        documented[key] = value.clone();
        for id in ["file.printBooklet", "app.printBooklet"] {
            check(app, id, key, &value, to_printer.clone());
        }
    }
    wrong.extend(in_dialog);
    if let Err(why) = designcraft_engine::check_keys("app.printBooklet", help, &documented) {
        wrong.push(format!("the description of app.printBooklet: {why}"));
    }
}

/// The fields of the Print Booklet dialog and the Print dialog a client can give, when it opens the dialog and after.
/// What it gives counts also over the settings the document stores.
fn check_dialogs(app: &mut DesignApp, wrong: &mut Vec<String>) {
    // Fields, then the parameters they stand for by their pointers.
    type Row = (Vec<(&'static str, Value)>, Vec<(&'static str, Value)>);
    let same = |key: &'static str, value: Value| -> Row { (vec![(key, value.clone())], vec![(key, value)]) };
    let booklet: Vec<Row> = vec![
        same("type", json!("twoUpConsecutive")),
        (vec![("type", json!("twoUp")), ("spaceBetween", json!("18 pt"))], vec![("type", json!("twoUpConsecutive")), ("spaceBetween", json!(18.0))]),
        same("paper", json!("A3")),
        (vec![("paper", json!("A3")), ("orientation", json!("portrait"))], vec![("orientation", json!("portrait"))]),
        (
            vec![("destination", json!("Lab")), ("copies", json!(3)), ("duplex", json!("longEdge"))],
            vec![("print", json!(true)), ("printer", json!("Lab")), ("copies", json!(3)), ("duplex", json!("longEdge"))],
        ),
    ];
    let print: Vec<Row> = vec![
        same("printer", json!("Lab")),
        same("copies", json!(3)),
        same("collate", json!(false)),
        (vec![("grayscale", json!(true))], vec![("colorMode", json!("gray"))]),
        (vec![("grayscale", json!(false))], vec![("colorMode", json!("unchanged"))]),
        (vec![("range", json!("range")), ("pages", json!("2-3"))], vec![("pages", json!("2-3"))]),
        (
            vec![("range", json!("layouts")), ("layouts", json!(["Wide"])), ("separateJobs", json!(true))],
            vec![("layouts", json!(["Wide"])), ("separateJobs", json!(true))],
        ),
        same("sequence", json!("odd")),
        same("sequence", json!("even")),
        same("reverseOrder", json!(true)),
        same("spreads", json!(true)),
        same("scaling", json!("exact")),
        same("duplex", json!("off")),
        same("media", json!("A4")),
        same("bleed", json!(true)),
        (vec![("marksCrop", json!(true))], vec![("marks/crop", json!(true))]),
        (vec![("marksBleed", json!(true))], vec![("marks/bleed", json!(true))]),
        (
            vec![("marksPageInfo", json!(true)), ("marksWeight", json!("1 pt")), ("marksOffset", json!("9 pt"))],
            vec![("marks/pageInfo", json!(true)), ("marks/weight", json!(1.0)), ("marks/offset", json!(9.0))],
        ),
        (vec![("marks", json!(true))], vec![("marks/crop", json!(true)), ("marks/bleed", json!(true)), ("marks/pageInfo", json!(true))]),
        (vec![("marks", json!(false))], vec![("marks/crop", json!(false))]),
        same("standard", json!("x4")),
        same("flatten", json!("high")),
        same("compressImages", json!(true)),
    ];
    let stored = json!({
        "copies": 4, "grayscale": true, "spreads": true, "scaling": "shrinkToFit", "duplex": "longEdge", "standard": "x1a", "flatten": "low",
        "marks": {"crop": true, "weight": 2, "offset": 3},
    });
    for settings in [json!({"clear": true}), json!({"settings": stored})] {
        app.run("document.outputSettings", with(&json!({"kind": "print"}), &settings)).unwrap();
        for (id, rows) in [("printBooklet", &booklet), ("print", &print)] {
            for (fields, expected) in rows {
                for at_once in [true, false] {
                    let given = if at_once {
                        Value::Object(fields.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect())
                    } else {
                        json!({})
                    };
                    call(app, "ui.dialog.open", json!({"id": id, "fields": given})).unwrap();
                    for (field, value) in fields.iter().filter(|_| !at_once) {
                        call(app, "ui.dialog.set", json!({"field": field, "value": value})).unwrap();
                    }
                    let d = app.ui.dialog.take().unwrap();
                    let sent = if id == "print" { Ok(print_params(&d)) } else { crate::dialogs::print_booklet_params(&d) };
                    let counts = |sent: &Value| expected.iter().all(|(pointer, value)| sent.pointer(&format!("/{pointer}")) == Some(value));
                    if !sent.as_ref().is_ok_and(counts) {
                        wrong.push(format!("{id} dialog, {fields:?} at once {at_once} over {settings}: {sent:?}"));
                    }
                }
            }
        }
    }
}

/// Every parameter the print commands have taken since before the Print dialog had sections, on every route: a command
/// sent through the control channel, which knows a command's keys by its description, the window's own command, the
/// dialogs, and a dialog's draft.
#[test]
fn every_print_parameter_counts_on_every_route() {
    let mut wrong = Vec::new();
    // Blank pages do for a booklet's sheets.
    let mut app = kit::app(5, true);
    app.services.write = Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string())));
    check_booklet(&mut app, &mut wrong);
    let mut app = document();
    check_print(&mut app, &mut wrong);
    check_dialogs(&mut app, &mut wrong);
    assert!(wrong.is_empty(), "{} of them don't count:\n{}", wrong.len(), wrong.join("\n"));
}

/// What a draft prints of the settings that name one another, when `stored` is stored with the document and a client gave
/// `given`, in this order. Without stored settings only the last value of each field counts; a stored setting counts
/// where nothing given says otherwise.
fn expected(stored: &Value, given: &[(&str, Value)]) -> Value {
    let last = |key: &str| given.iter().rev().find(|(field, _)| *field == key).map(|(_, value)| value.clone());
    let single_pages = given.iter().any(|(field, value)| *field == "sequence" && *value != "all");
    let spreads = last("spreads").unwrap_or_else(|| json!(!single_pages && stored["spreads"] == true));
    let sequence = last("sequence").or_else(|| stored.get("sequence").cloned()).unwrap_or(json!("all"));
    let sequence = if spreads == true { json!("all") } else { sequence };

    let marks = last("marks");
    let on = |field: &str, member: &str| last(field).unwrap_or_else(|| json!(marks.is_none() && stored["marks"][member] == true)) == true;
    let mut on = [on("marksCrop", "crop"), on("marksBleed", "bleed"), on("marksPageInfo", "pageInfo")];
    if marks == Some(json!(true)) && on == [false; 3] {
        on = [true; 3];
    }

    let mode = if stored["grayscale"] == true { json!("gray") } else { stored.get("colorMode").cloned().unwrap_or(json!("unchanged")) };
    let was_gray = mode == "gray" || given.iter().any(|(field, value)| *field == "grayscale" && *value == true);
    let mode = match last("grayscale") {
        Some(value) if value == true => json!("gray"),
        Some(_) if was_gray => json!("unchanged"),
        _ => mode,
    };
    json!({"spreads": spreads, "sequence": sequence, "marks": on, "colorMode": mode})
}

/// Regression: a setting that names others takes only what the document stores from them, never what the client gave,
/// also where that is the stored value. In every order, given as the dialog opens or after.
#[test]
fn what_a_client_gave_stays_whatever_comes_after() {
    let both = [json!(true), json!(false)];
    let values = |keys: &[&'static str], values: &[Value]| -> Vec<(&'static str, Value)> {
        keys.iter().flat_map(|key| values.iter().map(|value| (*key, value.clone()))).collect()
    };
    let mut order = values(&["spreads"], &both);
    order.extend(values(&["sequence"], &[json!("odd"), json!("even"), json!("all")]));
    let groups = [
        (order, vec![json!({"spreads": true}), json!({"sequence": "odd"}), json!({"spreads": false, "sequence": "even"})]),
        (
            values(&["marks", "marksCrop", "marksBleed", "marksPageInfo"], &both),
            vec![
                json!({"marks": {"crop": true, "bleed": false, "pageInfo": false}}),
                json!({"marks": {"crop": false, "bleed": true, "pageInfo": true}}),
                json!({"marks": {"crop": true, "bleed": true, "pageInfo": true}}),
            ],
        ),
        (values(&["grayscale"], &[json!(true), json!(false), Value::Null]), vec![json!({"grayscale": true}), json!({"colorMode": "rgb"})]),
    ];
    let mut app = kit::app(1, false);
    let mut wrong = Vec::new();
    for (steps, stored) in groups {
        for stored in std::iter::once(json!({})).chain(stored) {
            app.run("document.outputSettings", json!({"kind": "print", "clear": true})).unwrap();
            if stored != json!({}) {
                app.run("document.outputSettings", json!({"kind": "print", "settings": stored})).unwrap();
            }
            for (first, second) in steps.iter().flat_map(|first| steps.iter().map(move |second| (first, second))) {
                // How many of the two are given as the dialog opens.
                for at_open in 0..=2 {
                    if at_open == 2 && first.0 == second.0 {
                        continue;
                    }
                    let given = [first.clone(), second.clone()];
                    let (opening, after) = given.split_at(at_open);
                    let fields: Value =
                        opening.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect::<serde_json::Map<_, _>>().into();
                    call(&mut app, "ui.dialog.open", json!({"id": "print", "fields": fields})).unwrap();
                    for (field, value) in after {
                        call(&mut app, "ui.dialog.set", json!({"field": field, "value": value})).unwrap();
                    }
                    let sent = print_params(&app.ui.dialog.take().unwrap());
                    let marks = &sent["marks"];
                    let sent = json!({
                        "spreads": sent["spreads"], "sequence": sent["sequence"], "colorMode": sent["colorMode"],
                        "marks": [marks["crop"], marks["bleed"], marks["pageInfo"]],
                    });
                    // As the dialog opens, null is a field left out.
                    let counted: Vec<_> = given.iter().enumerate().filter(|(i, (_, value))| *i >= at_open || !value.is_null()).collect();
                    let counted: Vec<_> = counted.into_iter().map(|(_, step)| step.clone()).collect();
                    let expected = expected(&stored, &counted);
                    if sent != expected {
                        wrong.push(format!("{given:?}, {at_open} at once, over {stored}: {sent}, not {expected}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Regression: what the user picked in the window, and what the window made of a client's `marks`, stays like a field the
/// client gave, also where it is what the document stores.
#[test]
fn what_the_window_edited_stays_whatever_a_client_gives_after() {
    use egui::accesskit::Role::{CheckBox, ListBoxOption, ListItem, Row, TreeItem};
    let mut app = kit::app(4, true);
    let stored = json!({"spreads": true, "marks": {"crop": true, "bleed": true}});
    app.run("document.outputSettings", json!({"kind": "print", "settings": stored})).unwrap();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    // Off and on again: the stored values, and the user's.
    for _ in 0..2 {
        kit::click(&mut h, &[CheckBox], "Spreads", 0);
    }
    kit::click(&mut h, &[ListItem, ListBoxOption, Row, TreeItem], "Marks and Bleed", 0);
    for _ in 0..2 {
        kit::click(&mut h, &[CheckBox], "Crop Marks", 0);
    }
    let set = |h: &mut egui_kittest::Harness<'_, DesignApp>, field: &str, value: Value| {
        call(h.state_mut(), "ui.dialog.set", json!({"field": field, "value": value})).unwrap();
        kit::steps(h, 2);
        print_params(kit::draft(h))
    };
    let sent = set(&mut h, "sequence", json!("odd"));
    assert_eq!((&sent["spreads"], &sent["sequence"]), (&json!(true), &json!("all")));
    let sent = set(&mut h, "marks", json!(false));
    assert_eq!((&sent["marks"]["crop"], &sent["marks"]["bleed"]), (&json!(true), &json!(false)));

    call(h.state_mut(), "ui.dialog.open", json!({"id": "print", "fields": {"marks": true}})).unwrap();
    kit::steps(&mut h, 2);
    let sent = set(&mut h, "marks", json!(false));
    for mark in ["crop", "bleed", "pageInfo"] {
        assert_eq!(sent["marks"][mark], true, "{mark}");
    }
}
