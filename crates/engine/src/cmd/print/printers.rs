//! What the system's print queues offer: `file.printers`, `file.printerMedia` and `file.printerOptions`.

use serde_json::{Value, json};

use crate::cmd::{bad, str_param};
use crate::{Result, Session};

pub(super) fn printers() -> Value {
    let printers = craft_print::printer_queues();
    let default = printers.iter().find(|p| p.default).map(|p| p.name.clone());
    let names: Vec<_> = printers.into_iter().map(|p| p.name).collect();
    json!({"printers": names, "default": default})
}

/// Why `file.printerMedia` is disabled where the system prints without CUPS.
const NO_CUPS: &str = "only CUPS printers list their paper sizes, and this system prints without CUPS";

/// The command is registered on every system, so the command reference is the same wherever it is made.
pub(super) fn has_cups(_: &Session) -> std::result::Result<(), String> {
    if cfg!(unix) { Ok(()) } else { Err(NO_CUPS.into()) }
}

/// The paper sizes the queue `printer` offers, by their CUPS key, with their sides in points.
#[cfg(unix)]
pub(super) fn printer_media(_s: &mut Session, p: &Value) -> Result<Value> {
    let printer = str_param(p, "printer").ok_or_else(|| bad("file.printerMedia", "choose a printer"))?;
    let catalog = craft_print::cups::media_catalog(printer);
    Ok(
        json!({"sizes": catalog.sizes.iter().map(|size| json!({"key": size.key, "label": size.label, "width": size.width, "height": size.height})).collect::<Vec<_>>(), "default": catalog.default}),
    )
}

#[cfg(not(unix))]
pub(super) fn printer_media(_: &mut Session, _: &Value) -> Result<Value> {
    Err(bad("file.printerMedia", NO_CUPS))
}

pub(super) fn printer_options(_s: &mut Session, p: &Value) -> Result<Value> {
    let printer = str_param(p, "printer")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("file.printerOptions", "`printer` must be a non-empty printer name"))?;
    let options: Vec<Value> = craft_print::printer_options(printer)
        .into_iter()
        .map(|opt| {
            let choices: Vec<Value> = opt.choices.into_iter().map(|(value, label)| json!({"value": value, "label": label})).collect();
            json!({
                "key": opt.key,
                "label": opt.label,
                "group": opt.group,
                "default": opt.default,
                "choices": choices,
            })
        })
        .collect();
    Ok(json!({"printer": printer, "options": options}))
}
