//! The Print as Bitmap rows of the Print dialog's Advanced section: the fields `asBitmap` and `bitmapResolution`.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use designcraft_engine::cmd::{DEFAULT_PRINT_BITMAP_RESOLUTION, PRINT_BITMAP_RESOLUTIONS, check_print_parts};
use serde_json::{Value, json};

use super::{print_choice, seed_field};
use crate::dialogs::Dialog;
use crate::i18n::tr;

/// The `file.print` keys these rows write.
pub(super) const KEYS: [&str; 2] = ["asBitmap", "bitmapResolution"];

pub(super) fn rows(lang: &str, d: &Dialog) -> Vec<Param> {
    let text = |s: &str| tr(lang, s).to_owned();
    let (least, most) = (*PRINT_BITMAP_RESOLUTIONS.start(), *PRINT_BITMAP_RESOLUTIONS.end());
    let resolution = ParamKind::number(Some(least), Some(most), DEFAULT_PRINT_BITMAP_RESOLUTION, 1.0, 0);
    let mut rows = vec![
        Param::section(text("Bitmap")),
        Param::new("asBitmap", text("Print as Bitmap"), ParamKind::bool(false)),
        Param::new("bitmapResolution", text("Resolution (dpi):"), resolution).enabled_when("asBitmap", true),
    ];
    if d.b("asBitmap") {
        let note = "Pages are sent as pictures. The printer's own resolution should be at least this.";
        rows.push(Param::content_line("bitmapNote", text(note)));
    }
    rows
}

pub(super) fn seed(d: &mut Dialog, p: &Value) {
    for key in KEYS {
        seed_field(d, p, key);
    }
}

pub(super) fn params(d: &Dialog, p: &mut Value) {
    p["asBitmap"] = json!(d.b("asBitmap"));
    p["bitmapResolution"] = print_choice(d, "bitmapResolution", json!(DEFAULT_PRINT_BITMAP_RESOLUTION));
}

/// Why these settings can't print, with the colour mode of Output.
pub(super) fn check(d: &Dialog) -> Option<String> {
    let mut job = json!({"colorMode": print_choice(d, "colorMode", json!("unchanged"))});
    params(d, &mut job);
    check_print_parts(&job).err().map(|e| e.to_string())
}

/// What to say through the polite live region when an edit turned `before` into `after`: that the resolution became
/// available or stopped being so.
pub(super) fn announcement(lang: &str, before: &Dialog, after: &Dialog) -> Option<String> {
    let said = match (before.b("asBitmap"), after.b("asBitmap")) {
        (false, true) => "Resolution available",
        (true, false) => "Resolution unavailable: Print as Bitmap is off",
        _ => return None,
    };
    Some(tr(lang, said).to_owned())
}
