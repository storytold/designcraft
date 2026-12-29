//! Print › Marks and Bleed: the document's bleed and the printer's marks.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::{Value, json};

use super::{SectionSpec, seed_field};
use crate::DesignApp;
use crate::dialogs::{Dialog, marks_params};

pub(super) const SECTION: SectionSpec =
    SectionSpec { keys: &["bleed", "marks"], seed, params, check, ..SectionSpec::new("marksAndBleed", "Marks and Bleed", rows) };

/// The fields of the three marks and the member of `marks` each one is.
const MARKS: [(&str, &str); 3] = [("marksCrop", "crop"), ("marksBleed", "bleed"), ("marksPageInfo", "pageInfo")];

/// How many characters wide a mark measure (weight, offset) asks to be.
const MEASURE_CHARS: u16 = 8;

fn rows(app: &mut DesignApp, _: &Dialog) -> Vec<Param> {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    vec![
        Param::new("bleed", tr("Include document bleed"), ParamKind::bool(false)),
        Param::new("marksCrop", tr("Crop Marks"), ParamKind::bool(false)),
        Param::new("marksBleed", tr("Bleed Marks"), ParamKind::bool(false)),
        Param::new("marksPageInfo", tr("Page Information"), ParamKind::bool(false)),
        Param::new("marksWeight", tr("Weight:"), ParamKind::text("0.25 pt")).field_chars(MEASURE_CHARS),
        Param::new("marksOffset", tr("Offset:"), ParamKind::text("6 pt")).field_chars(MEASURE_CHARS),
    ]
}

/// Whether one of the marks is ticked.
fn any_mark(d: &Dialog) -> bool {
    MARKS.iter().any(|(field, _)| d.b(field))
}

/// Takes the marks away while they are the ones the document stores. Marks chosen since then stay.
pub(super) fn drop_stored(d: &mut Dialog) {
    let stored = super::opened(d, "marks");
    if MARKS.iter().all(|(field, member)| stored[*member] == d.b(field)) {
        for (field, _) in MARKS {
            d.fields.insert(field.into(), json!(false));
        }
    }
}

/// Turns a draft's `marks: true`, which the control channel may set, into the three marks, so the check boxes show what
/// prints and unticking them holds.
pub(super) fn expand_marks(d: &mut Dialog) {
    if d.b("marks") && !any_mark(d) {
        for (field, _) in MARKS {
            d.fields.insert(field.into(), json!(true));
        }
    }
    d.fields.remove("marks");
}

fn seed(d: &mut Dialog, p: &Value) {
    seed_field(d, p, "bleed");
    match p.get("marks") {
        Some(Value::Bool(on)) => {
            for (field, _) in MARKS {
                d.fields.insert(field.into(), json!(on));
            }
        }
        Some(Value::Object(marks)) => {
            for (field, member) in MARKS {
                d.fields.insert(field.into(), json!(marks.get(member).and_then(Value::as_bool).unwrap_or(false)));
            }
            for (field, member) in [("marksWeight", "weight"), ("marksOffset", "offset")] {
                if let Some(points) = marks.get(member).and_then(Value::as_f64) {
                    d.set_measure(field, points);
                }
            }
        }
        _ => {}
    }
}

fn params(d: &Dialog, p: &mut Value) {
    let mut marks = marks_params(d);
    // The control channel's `marks: true` is all three marks, before the dialog has shown them.
    if d.b("marks") && !any_mark(d) {
        for (_, member) in MARKS {
            marks[member] = json!(true);
        }
    }
    p["bleed"] = json!(d.b("bleed"));
    p["marks"] = marks;
}

/// Why the mark weight or offset can't be used, when marks are on and the text is no measure.
fn check(d: &Dialog) -> Option<String> {
    if !any_mark(d) && !d.b("marks") {
        return None;
    }
    [("marksWeight", "Enter the mark weight as a measure."), ("marksOffset", "Enter the mark offset as a measure.")]
        .into_iter()
        .find(|(field, _)| d.fields.contains_key(*field) && d.pt(field).is_none())
        .map(|(_, why)| why.to_string())
}
