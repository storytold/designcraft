//! Print › Setup: what its rows do to each other, the numbers it shows, and the parameters its fields stand for.

use super::super::table_layout_kit as kit;
use super::tests::click_announcements;
use super::{print_params, print_seed, refusal, settings::stored_form};
use crate::DesignApp;
use crate::dialogs::Dialog;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

type Harness = egui_kittest::Harness<'static, DesignApp>;

const CHECK: &[Role] = &[Role::CheckBox];

/// The dialog open on Setup, over `pages` pages.
fn open(pages: u64) -> Harness {
    let mut app = kit::app(pages, false);
    crate::dialogs::open_print(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("setup"));
    let mut h = kit::harness(app);
    kit::steps(&mut h, 3);
    h
}

fn set(h: &mut Harness, key: &str, value: Value) {
    h.state_mut().ui.dialog.as_mut().unwrap().set_field(key, value);
    kit::steps(h, 4);
}

fn params(h: &Harness) -> Value {
    print_params(kit::draft(h))
}

fn says(h: &Harness, text: &str) -> bool {
    let has = |node: &egui_kittest::Node<'_>| {
        let node = node.accesskit_node();
        node.label().is_some_and(|name| name.contains(text)) || node.value().is_some_and(|value| value.contains(text))
    };
    h.query_all(egui_kittest::kittest::By::new()).any(|node| has(&node))
}

/// The announcements made after the field `key` is set to `value`, frame by frame.
fn heard(h: &mut Harness, key: &str, value: Value) -> Vec<String> {
    let _ = craft_ui::runtime::frame::take_output(&h.ctx);
    h.state_mut().ui.dialog.as_mut().unwrap().set_field(key, value);
    let mut out = Vec::new();
    for _ in 0..6 {
        kit::steps(h, 1);
        out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    out
}

/// Scale To Fit, tiles and thumbnails turn each other off and say so, so no two of them reach the engine together.
#[test]
fn fit_tiles_and_thumbnails_exclude_each_other() {
    let mut h = open(3);
    set(&mut h, "paperSize", json!("paper:a5"));
    assert_eq!((&params(&h)["scaling"], &params(&h)["paper"]), (&json!("shrinkToFit"), &json!({"size": "a5"})));
    click_announcements(&mut h, Role::CheckBox, "Tile");
    let p = params(&h);
    assert_eq!((&p["scaling"], &p["tile"]["mode"]), (&json!("exact"), &json!("auto")), "{p}");
    assert!(says(&h, "Page Position doesn't apply"));

    h.get_by_role_and_label(Role::CheckBox, "Thumbnails").scroll_to_me();
    kit::steps(&mut h, 2);
    let said = click_announcements(&mut h, Role::CheckBox, "Thumbnails");
    assert!(said.iter().any(|text| text == "Tile turned off for thumbnails"), "{said:?}");
    let p = params(&h);
    assert_eq!((&p["thumbnails"], &p["tile"], &p["scaling"]), (&json!({"perSheet": 4}), &Value::Null, &json!("shrinkToFit")), "{p}");

    click_announcements(&mut h, Role::CheckBox, "Tile");
    kit::pick_named_like(&mut h, "Tile", 0, "Auto Justified");
    let p = params(&h);
    assert_eq!((&p["thumbnails"], &p["tile"]["mode"]), (&Value::Null, &json!("autoJustified")), "{p}");
    assert!(refusal(kit::draft(&h)).is_none());
    // The control channel can set what the rows don't allow: the draft settles it.
    set(&mut h, "scaling", json!("shrinkToFit"));
    assert_eq!(params(&h)["scaling"], "exact");
}

/// False and no text turn tiles off and give the orientation back, also where the job is confirmed before the dialog is shown
/// again; the two controls that stand for `tile` can't be set beside it.
#[test]
fn off_is_off_however_it_is_given() {
    for off in [json!(false), json!("")] {
        let mut h = open(1);
        set(&mut h, "tile", off.clone());
        set(&mut h, "orientation", off.clone());
        let p = params(&h);
        assert!(p["tile"].is_null() && refusal(kit::draft(&h)).is_none(), "{p}");
        assert_eq!((kit::draft(&h).s("tile"), kit::draft(&h).s("orientation")), ("off".to_owned(), "auto".to_owned()));
        assert!(!kit::draft(&h).b("tiled"));
        // Refused for something else, so that no job goes to a printer.
        let draft = h.state_mut().ui.dialog.as_mut().unwrap();
        for (key, value) in [("tile", off.clone()), ("orientation", off.clone()), ("marksCrop", json!(true)), ("marksOffset", json!("far"))] {
            draft.set_field(key, value);
        }
        assert!(crate::dialogs::confirm(h.state_mut()).is_err());
        let confirmed = params(&h);
        assert_eq!((&confirmed["tile"], &confirmed["orientation"]), (&p["tile"], &p["orientation"]), "given as {off}");
    }
    assert!(super::field_refusal("print", ["tiled"]).is_some() && super::field_refusal("print", ["tile"]).is_none());
}

/// The fields of a custom paper are always there: a named paper shows its size in them, dimmed, and what was typed for a custom
/// one is kept meanwhile and not sent.
#[test]
fn a_named_paper_shows_its_size() {
    let mut h = open(1);
    let field = |h: &Harness, name: &str| {
        let field = h.query_all_by_label_contains(name).find(|node| kit::FIELD.contains(&node.accesskit_node().role()));
        let field = field.unwrap_or_else(|| panic!("no field {name}"));
        (field.accesskit_node().value().unwrap_or_default(), field.accesskit_node().is_disabled())
    };
    assert!(field(&h, "Width").1 && field(&h, "Offset").1, "the printer's own paper has no size to type");
    set(&mut h, "paperSize", json!("custom"));
    assert!(!field(&h, "Width").1 && !field(&h, "Offset").1);
    kit::type_and_commit_named_like(&mut h, "Width", 0, "700 pt");
    assert_eq!(params(&h)["paper"], json!({"size": "custom", "width": 700.0}));
    set(&mut h, "paperSize", json!("paper:a5"));
    let (a5, dimmed) = field(&h, "Width");
    let unit = kit::draft(&h).unit;
    assert!(dimmed && designcraft_geom::parse_measure(&a5, unit).is_ok_and(|width| (width - 419.5).abs() < 1.0), "{a5}");
    assert_eq!(params(&h)["paper"], json!({"size": "a5"}));
    set(&mut h, "paperSize", json!("custom"));
    assert_eq!(params(&h)["paper"], json!({"size": "custom", "width": 700.0}), "what was typed is still there");
}

/// With Constrain Proportions one percentage follows the other; full size in both directions is sent as Actual Size was.
#[test]
fn one_percentage_follows_the_other() {
    let mut h = open(1);
    kit::click(&mut h, &[Role::RadioButton], "Scale:", 0);
    // The first Width and Height are the paper's.
    assert_eq!((&params(&h)["scaling"], &params(&h)["scale"]), (&json!("exact"), &Value::Null));
    kit::type_and_commit_named_like(&mut h, "Width", 1, "80");
    let sides = |h: &Harness| ["width", "height"].map(|side| params(h)["scale"][side].as_f64().unwrap());
    assert_eq!(sides(&h), [80.0, 80.0]);
    assert!(params(&h).get("scaling").is_none(), "one key names the scale");
    kit::click(&mut h, CHECK, "Constrain Proportions", 0);
    kit::type_and_commit_named_like(&mut h, "Height", 1, "50");
    assert_eq!(sides(&h), [80.0, 50.0]);
}

/// The percentage of Scale To Fit and the number of sheets are those of the layout, and follow the settings.
#[test]
fn the_numbers_follow_the_layout() {
    let mut h = open(5);
    set(&mut h, "marksCrop", json!(true));
    set(&mut h, "paperSize", json!("paper:letter"));
    assert!(says(&h, "Scale To Fit (") && !says(&h, "Scale To Fit (100%)"));
    assert!(says(&h, "5 sheets"));
    set(&mut h, "paperSize", json!("paper:tabloid"));
    assert!(says(&h, "Scale To Fit (100%)"));
    let said = heard(&mut h, "thumbnails", json!(true));
    assert!(says(&h, "2 sheets"));
    assert!(said.iter().any(|text| text.contains("2 sheets")), "{said:?}");
}

/// Manual shows where the rulers have their zero, and sends what stands in its fields.
#[test]
fn manual_starts_from_the_rulers_zero() {
    let mut app = kit::app(1, false);
    app.session
        .edit(|d, _| {
            d.settings.zero_point = [200.0, 300.0];
            Ok(())
        })
        .unwrap();
    crate::dialogs::open_print(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("setup"));
    let mut h = kit::harness(app);
    set(&mut h, "paperSize", json!("paper:a6"));
    set(&mut h, "tile", json!("manual"));
    let zero = |h: &Harness| [0, 1].map(|axis| params(h)["tileZeroPoint"][axis].as_f64().unwrap());
    let near = |a: [f64; 2], b: [f64; 2]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.05);
    assert!(near(zero(&h), [200.0, 300.0]), "{:?}", zero(&h));
    set(&mut h, "tileX", json!("500 pt"));
    assert!(near(zero(&h), [500.0, 300.0]), "{:?}", zero(&h));
    let settings = &h.state().session.doc().unwrap().doc.settings;
    assert_eq!(settings.zero_point, [200.0, 300.0], "the document keeps its own");
    assert!(stored_form(&params(&h)).get("tileZeroPoint").is_none());
}

/// A measure that can't be read, and sizes the engine refuses, keep the dialog open on Setup.
#[test]
fn wrong_measures_are_refused_in_the_dialog() {
    let draft = |fields: Value| {
        let mut d = Dialog::new("print", super::defaults());
        d.fields.extend(fields.as_object().unwrap().clone());
        refusal(&d).map(|(section, why)| (section.id, why))
    };
    assert_eq!(draft(json!({})), None);
    assert_eq!(draft(json!({"paperSize": "custom"})), None, "both sides are automatic");
    assert_eq!(draft(json!({"paperSize": "custom", "paperWidth": "auto", "paperHeight": "300 pt"})), None);
    for (fields, says) in [
        (json!({"paperSize": "custom", "paperWidth": "wide"}), "paper width as a measure"),
        (json!({"paperSize": "custom", "paperWidth": "5 pt"}), "between 7.2 and 14400 pt"),
        (json!({"paperSize": "paper:foolscap"}), "unknown paper `foolscap`"),
        (json!({"tile": "auto", "overlap": "much"}), "tile overlap as a measure"),
        (json!({"tile": "manual", "tileX": "left"}), "zero point as measures"),
    ] {
        let (section, why) = draft(fields.clone()).unwrap_or_else(|| panic!("{fields} is refused"));
        assert!(section == "setup" && why.contains(says), "{fields}: {section}: {why}");
    }
}

/// What a document keeps of the paper comes back out of the dialog as it went in, in every unit.
#[test]
fn stored_paper_settings_survive_the_dialog() {
    let papers = [
        Value::Null,
        json!({"size": "legal-half"}),
        json!({"size": "custom"}),
        json!({"size": "custom", "width": 300.25, "height": 1000.0 / 3.0, "offset": 7.77, "gap": 12.5, "transverse": true}),
    ];
    let ways = [
        json!({"scaling": "shrinkToFit"}),
        json!({"scaling": "exact"}),
        json!({"scale": {"width": 80, "height": 80}}),
        json!({"scale": {"width": 33.25, "height": 210}, "tile": {"mode": "auto", "overlap": 14.2}}),
        json!({"scaling": "exact", "tile": {"mode": "autoJustified", "overlap": 0.0}}),
        json!({"scaling": "exact", "tile": {"mode": "manual"}}),
        json!({"scaling": "shrinkToFit", "thumbnails": {"perSheet": 16}}),
    ];
    let stands = [json!({}), json!({"orientation": "reverseLandscape", "position": "topLeft"}), json!({"position": "centerVertically"})];
    for (round, unit) in designcraft_geom::Unit::ALL.into_iter().cycle().take(84).enumerate() {
        let mut given = json!({});
        if let Some(paper) = papers.get(round % papers.len()).filter(|paper| paper.is_object()) {
            given["paper"] = paper.clone();
        }
        for part in [&ways[round / 4 % ways.len()], &stands[round % stands.len()]] {
            given.as_object_mut().unwrap().extend(part.as_object().unwrap().clone());
        }
        let mut d = Dialog::new("print", super::defaults());
        d.unit = unit;
        print_seed(&mut d, &given);
        let back = stored_form(&print_params(&d));
        for key in ["paper", "orientation", "position", "scaling", "scale", "tile", "thumbnails"] {
            assert_eq!(back.get(key), given.get(key), "`{key}` in {unit:?} of {given}");
        }
    }
}

/// The dialog opens on what a document keeps of the paper, and says nothing of settings it could not use.
#[test]
fn the_dialog_opens_on_the_stored_paper() {
    let mut app = kit::app(2, false);
    let settings = json!({"paper": {"size": "a5"}, "scaling": "exact", "tile": {"mode": "auto", "overlap": 18.0}, "orientation": "portrait"});
    app.run("document.outputSettings", json!({"kind": "print", "settings": settings})).unwrap();
    crate::dialogs::open_print(&mut app);
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!(d.s("status"), "");
    let kept = stored_form(&print_params(d));
    for (key, value) in settings.as_object().unwrap() {
        assert_eq!(&kept[key], value, "`{key}`");
    }
}

/// A paper of the queue's own goes with the job as its key, never into the document, and is forgotten with the queue.
#[test]
fn a_queues_own_paper_is_its_key() {
    let mut d = Dialog::new("print", super::defaults());
    d.fields.insert("paperSize".into(), json!("printer:A4.Borderless"));
    assert_eq!((&print_params(&d)["media"], print_params(&d).get("paper")), (&json!("A4.Borderless"), None));
    assert!(stored_form(&print_params(&d)).get("media").is_none());
    d.set_field("printer", json!("Another"));
    assert_eq!(print_params(&d)["media"], Value::Null);
    d.fields.insert("paperSize".into(), json!("paper:a4"));
    d.set_field("printer", json!("A third"));
    assert_eq!(print_params(&d)["paper"], json!({"size": "a4"}), "a named size is every printer's");
}

/// The Summary counts the sheets with the margins the queue has on the paper, as the job will, also of a paper the queue lists
/// lying on its side. Without them there is no count, in the Summary and under the preview, and the Summary says why.
#[cfg(unix)]
#[test]
fn the_sheets_are_counted_with_the_queues_margins() {
    use crate::dialogs::print_controls::{QueueDraft, paper};
    let mut app = kit::app(1, false);
    app.run("file.new", json!({"width": 1190.55, "height": 1683.78})).unwrap();
    let tiled = json!({"printer": "Office", "section": "summary", "paperSize": "paper:a4", "scaling": "exact", "tile": "auto"});
    let mut d = super::draft(&mut app, tiled);
    let queue = || QueueDraft::answered("Office", Vec::new());
    for (queue, margins, sheets) in [
        (queue(), None, None),
        (queue().offering("A4", (595.0, 842.0), [0.0; 4]), Some([0.0; 4]), Some("4")),
        (queue().offering("A4", (595.0, 842.0), [18.0; 4]), Some([18.0; 4]), Some("9")),
        (queue().offering("Wide", (842.0, 595.0), [10.0, 20.0, 30.0, 40.0]), Some([20.0, 30.0, 40.0, 10.0]), Some("9")),
    ] {
        d.print_queue = queue;
        assert_eq!(paper(&d, &super::setup::paper_choice(&d)).paper.unwrap().margins, margins);
        let rows = (super::section("summary").unwrap().rows)(&mut app, &d);
        let count = rows.iter().find(|row| row.key == "summary.sheets").map(|row| format!("{:?}", row.kind));
        assert_eq!(count.is_some(), sheets.is_some(), "{count:?}");
        if let (Some(count), Some(sheets)) = (count, sheets) {
            assert!(count.contains(&format!("\"{sheets}\"")), "{count}, not {sheets}");
        }
        let why = rows.iter().any(|row| format!("{row:?}").contains("The number of sheets of paper isn't given"));
        assert_eq!(why, sheets.is_none());
    }
    // The control channel's draft, on a queue without a word about its papers: no count under the preview either.
    let mut h = open(1);
    set(&mut h, "paperSize", json!("paper:a6"));
    assert!(says(&h, "1 sheet"));
    set(&mut h, "tile", json!("auto"));
    assert!(!says(&h, " sheets"));
}
