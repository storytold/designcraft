//! Print › Graphics: how much of the images and fonts goes to the printer. The dialog's fields have the names of the
//! `file.print` keys.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use designcraft_engine::cmd::check_print_graphics;
use serde_json::{Value, json};

use super::host::choice;
use super::{SectionSpec, print_choice, seed_field};
use crate::DesignApp;
use crate::dialogs::Dialog;

pub(super) const SECTION: SectionSpec =
    SectionSpec { keys: &["sendData", "compressImages", "fonts"], seed, params, check, ..SectionSpec::new("graphics", "Graphics", rows) };

const SEND_DATA: [(&str, &str); 4] = [("all", "All"), ("optimized", "Optimized Subsampling"), ("proxy", "Proxy"), ("none", "None")];
const FONTS: [(&str, &str); 2] = [("complete", "Complete"), ("subset", "Subset")];

fn rows(app: &mut DesignApp, _: &Dialog) -> Vec<Param> {
    let lang = app.ui.language.as_str();
    let text = |s: &str| crate::i18n::tr(lang, s).to_owned();
    vec![
        Param::section(text("Images")),
        Param::new("sendData", text("Send Data:"), choice(lang, &SEND_DATA, ParamKind::choice)),
        Param::new("compressImages", text("Compress images"), ParamKind::bool(false)),
        Param::section(text("Fonts")),
        Param::new("fonts", text("Download:"), choice(lang, &FONTS, |options, _| ParamKind::choice(options, Some("subset".to_owned())))),
        Param::content_line("fontsNote", text("Fonts are embedded in the PDF sent to the printer.")),
    ]
}

fn seed(d: &mut Dialog, p: &Value) {
    for key in SECTION.keys {
        seed_field(d, p, key);
    }
}

fn params(d: &Dialog, p: &mut Value) {
    p["sendData"] = print_choice(d, "sendData", json!("all"));
    p["compressImages"] = json!(d.b("compressImages"));
    p["fonts"] = print_choice(d, "fonts", json!("subset"));
}

fn check(d: &Dialog) -> Option<String> {
    let mut job = json!({});
    params(d, &mut job);
    check_print_graphics(&job).err().map(|e| e.to_string())
}
