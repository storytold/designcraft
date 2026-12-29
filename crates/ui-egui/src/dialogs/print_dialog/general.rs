//! Print › General: copies, the pages and their order.

use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::layout_components::Row;
use designcraft_engine::cmd::check_print_parts;
use serde_json::{Value, json};

use super::host::choice;
use super::{CARRIED, SectionSpec, print_choice, seed_field};
use crate::DesignApp;
use crate::dialogs::Dialog;

pub(super) const SECTION: SectionSpec = SectionSpec {
    keys: &["copies", "collate", "reverseOrder", "pages", "layouts", "separateJobs", "sequence", "spreads"],
    seed,
    params,
    check,
    announcement,
    ..SectionSpec::new("general", "General", rows)
};

/// The choices of the Pages group: all, a typed range, the layouts ticked.
const RANGES: [(&str, &str); 3] = [("all", "All"), ("range", "Range:"), ("layouts", "Layouts:")];

/// A choice of pages the group doesn't have prints every page, so it shows as that.
pub(super) fn settle(d: &mut Dialog) {
    if !RANGES.iter().any(|(id, _)| *id == d.s("range")) {
        d.fields.insert("range".into(), json!("all"));
    }
}

/// The names of the layouts of the draft's document.
fn document_layouts(app: &DesignApp, d: &Dialog) -> Vec<String> {
    super::document(app, d).map(|st| st.doc.layouts().into_iter().map(|l| l.name).collect()).unwrap_or_default()
}

/// The layouts the draft names.
fn drafted_layouts(d: &Dialog) -> Vec<String> {
    d.fields.get("layouts").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// The layouts to choose from: the document's, when it has more than one or the draft prints layouts, and those only the
/// draft names, so each one that would print or be refused has a tick to take away.
fn layouts(app: &DesignApp, d: &Dialog) -> Vec<String> {
    let mut names = document_layouts(app, d);
    if names.len() < 2 && d.s("range") != "layouts" {
        return Vec::new();
    }
    for name in drafted_layouts(d) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Why the layouts can't print, when the document has one of them no longer.
pub(super) fn missing_layout(app: &DesignApp, d: &Dialog) -> Option<String> {
    let names = document_layouts(app, d);
    let gone = drafted_layouts(d).into_iter().find(|name| d.s("range") == "layouts" && !names.contains(name))?;
    Some(crate::i18n::tr(&app.ui.language, "The document has no layout named {name}.").replace("{name}", &gone))
}

fn rows(app: &mut DesignApp, d: &Dialog) -> Vec<Param> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let layouts = layouts(app, d);
    let ranges: Vec<(&str, &str)> = RANGES.into_iter().filter(|(id, _)| *id != "layouts" || !layouts.is_empty()).collect();
    let mut rows = vec![
        Param::new("copies", tr("Copies:"), ParamKind::int(Some(1), Some(999), 1)),
        // One copy has nothing to collate.
        Param::new("collate", tr("Collate"), ParamKind::bool(true)).enabled_above("copies", 1.0),
        Param::new("reverseOrder", tr("Reverse Order"), ParamKind::bool(false)),
        Param::new("range", tr("Pages:"), choice(lang, &ranges, ParamKind::radio)),
        // Under the option, not beside it: craft-libs can lose the radio of an option with a row beside it, and the click on
        // it. `beside_previous` comes back once the pinned craft-libs builds that radio in every run of its body.
        Param::new("pages", tr("Pages:"), ParamKind::text("1")).under_option("range").hide_caption().enabled_when("range", "range"),
    ];
    if !layouts.is_empty() {
        rows.push(layouts_row(tr("Layouts:"), layouts).enabled_when("range", "layouts"));
        rows.push(Param::new("separateJobs", tr("Print each layout separately"), ParamKind::bool(false)).enabled_when("range", "layouts"));
    }
    let sequences = [("all", "All Pages"), ("even", "Even Pages Only"), ("odd", "Odd Pages Only")];
    rows.extend([
        Param::section(tr("Page Order")),
        // Odd and even are positions of single pages, which a job of spreads has none of.
        Param::new("sequence", tr("Sequence:"), choice(lang, &sequences, ParamKind::choice)).enabled_when("spreads", false),
        Param::new("spreads", tr("Spreads"), ParamKind::bool(false)).on_change(|fields| {
            if fields.bool("spreads") == Some(true) {
                fields.set("sequence", "all");
            }
        }),
    ]);
    rows
}

/// The layouts to print, a check box each; the field holds the ticked names in document order.
fn layouts_row(label: String, names: Vec<String>) -> Param {
    let all = FieldValue::Json(json!(names));
    Param::custom("layouts", label, move |ui, fields, _| {
        let chosen = ticked(fields);
        let mut next = chosen.clone();
        let shown = Row::new().id_salt("print_layouts").wrap(true).show(ui, |ui, _| {
            for name in &names {
                let checked = chosen.contains(name);
                let out = Checkbox::new(Bind::given(checked)).label(name.clone()).id_salt(("print_layout", name.clone())).show(ui);
                match out.events.committed().copied() {
                    Some(true) if !checked => next.push(name.clone()),
                    Some(false) if checked => next.retain(|kept| kept != name),
                    _ => {}
                }
            }
        });
        if next != chosen {
            let next: Vec<&String> = names.iter().filter(|name| next.contains(name)).collect();
            fields.set("layouts", FieldValue::Json(json!(next)));
        }
        shown.output
    })
    .opens_with(all)
}

fn ticked(fields: &DialogFields) -> Vec<String> {
    match fields.get("layouts") {
        Some(FieldValue::Json(v)) => serde_json::from_value(v.clone()).unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn seed(d: &mut Dialog, p: &Value) {
    for key in ["copies", "collate", "sequence", "reverseOrder", "spreads"] {
        seed_field(d, p, key);
    }
    // The command prints one copy for 0, which the field would refuse.
    if p["copies"].as_f64() == Some(0.0) {
        d.fields.insert("copies".into(), json!(1));
    }
}

/// Takes away spreads that are on only because the document stores them.
pub(super) fn drop_stored_spreads(d: &mut Dialog) {
    if *super::opened(d, "spreads") == true {
        d.fields.insert("spreads".into(), json!(false));
    }
}

fn params(d: &Dialog, p: &mut Value) {
    let spreads = d.b("spreads");
    p["copies"] = json!(d.n("copies").unwrap_or(1.0).max(1.0) as u64);
    p["collate"] = d.fields.get("collate").filter(|v| !v.is_null()).cloned().unwrap_or(json!(true));
    p["pages"] = if d.s("range") == "range" { json!(d.s("pages")) } else { Value::Null };
    if d.s("range") == "layouts" {
        p["layouts"] = d.fields.get("layouts").cloned().unwrap_or_else(|| json!([]));
        p["separateJobs"] = json!(d.b("separateJobs"));
    }
    p["sequence"] = if spreads { json!("all") } else { print_choice(d, "sequence", json!("all")) };
    p["reverseOrder"] = json!(d.b("reverseOrder"));
    p["spreads"] = json!(spreads);
}

fn check(d: &Dialog) -> Option<String> {
    copies_error(d).or_else(|| groups_error(d)).or_else(|| {
        let none = d.fields.get("layouts").is_none_or(|v| v.as_array().is_some_and(Vec::is_empty));
        (d.s("range") == "layouts" && none).then(|| "Choose at least one layout.".to_string())
    })
}

/// Why the Copies field can't print as typed: a value that isn't a whole number from 1 to 999. Left empty, the job
/// prints one copy.
fn copies_error(d: &Dialog) -> Option<String> {
    let typed = match d.fields.get("copies") {
        None | Some(Value::Null) => return None,
        Some(Value::String(s)) if s.trim().is_empty() => return None,
        Some(_) => d.n("copies"),
    };
    match typed {
        Some(n) if n.fract() == 0.0 && (1.0..=999.0).contains(&n) => None,
        _ => Some("Copies must be a whole number from 1 to 999.".to_string()),
    }
}

/// Why several copies can't come out as whole sets: the document's stored settings split the job by pages, which no row
/// shows.
fn groups_error(d: &Dialog) -> Option<String> {
    let mut job = json!({"pagesPerJob": d.fields.get(CARRIED)?.get("pagesPerJob")?});
    params(d, &mut job);
    let why = "The saved print settings split the job into groups of pages. Turn Collate off to print several copies.";
    check_print_parts(&job).err().map(|_| why.to_owned())
}

/// What to say through the polite live region when an edit turned `before` into `after`: that Collate, away from the
/// copies that changed, became available or stopped being so.
fn announcement(lang: &str, before: &Dialog, after: &Dialog) -> Option<String> {
    let several = |d: &Dialog| d.n("copies").is_some_and(|n| n > 1.0);
    let said = match (several(before), several(after)) {
        (false, true) => "Collate available",
        (true, false) => "Collate unavailable: there is one copy",
        _ => return None,
    };
    Some(crate::i18n::tr(lang, said).to_owned())
}
