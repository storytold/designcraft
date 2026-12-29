//! Print › Output: the colours the pages print in and the PDF standard.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::{Value, json};

use super::host::choice;
use super::{SectionSpec, color, print_choice};
use crate::DesignApp;
use crate::dialogs::Dialog;

pub(super) const SECTION: SectionSpec = SectionSpec {
    keys: &["colorMode", "grayscale", "textAsBlack", "standard"],
    seed,
    params,
    check: color::output_check,
    ..SectionSpec::new("output", "Output", rows)
};

fn rows(app: &mut DesignApp, d: &Dialog) -> Vec<Param> {
    let mut rows = color::output_rows(app, d);
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let standards = [("none", "None"), ("x1a", "PDF/X-1a:2003"), ("x4", "PDF/X-4")];
    rows.push(Param::new("standard", tr("Standard:"), choice(lang, &standards, ParamKind::choice)));
    rows
}

fn seed(d: &mut Dialog, p: &Value) {
    color::output_seed(d, p);
    // Every value but a name prints without a standard.
    if let Some(standard) = p.get("standard").filter(|v| !v.is_null()) {
        let name = standard.as_str().filter(|name| !name.trim().is_empty()).unwrap_or("none");
        d.fields.insert("standard".into(), json!(name));
    }
}

fn params(d: &Dialog, p: &mut Value) {
    color::output_params(d, p);
    p["standard"] = print_choice(d, "standard", json!("none"));
}
