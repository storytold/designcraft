//! What of the document prints on each page: `layers`, `nonPrinting` and `guides`. Export PDF and Print Booklet take the
//! same keys.

use designcraft_pdf::{ExportScope, LayerSet, PrintedGuides};
use serde_json::Value;

use super::bool_opt;
use crate::Result;
use crate::cmd::bad;

const LAYERS: [(&str, LayerSet); 3] = [("visiblePrintable", LayerSet::VisiblePrintable), ("visible", LayerSet::Visible), ("all", LayerSet::All)];

/// The layers and objects `p` asks command `id` to draw.
pub(crate) fn scope(id: &str, p: &Value) -> Result<ExportScope> {
    let layers = match p.get("layers") {
        None | Some(Value::Null) => LayerSet::default(),
        Some(v) => LAYERS
            .iter()
            .find(|(name, _)| v.as_str() == Some(name))
            .map(|(_, layers)| *layers)
            .ok_or_else(|| bad(id, "`layers` must be visiblePrintable, visible or all"))?,
    };
    Ok(ExportScope { layers, non_printing: bool_opt(id, p, "nonPrinting", false)? })
}

/// The guides `p` asks command `id` to draw: `guides` true (both kinds), or an object with `rulers` and `baselineGrid`.
pub(crate) fn guides(id: &str, p: &Value) -> Result<PrintedGuides> {
    let members = match p.get("guides") {
        None | Some(Value::Null) => return Ok(PrintedGuides::default()),
        Some(Value::Bool(on)) => return Ok(PrintedGuides { rulers: *on, baseline_grid: *on }),
        Some(Value::Object(members)) => members,
        Some(_) => return Err(bad(id, "`guides` must be a boolean or an object with rulers and baselineGrid")),
    };
    if let Some(key) = members.keys().find(|key| !matches!(key.as_str(), "rulers" | "baselineGrid")) {
        return Err(bad(id, format!("unknown `guides.{key}` (one of rulers, baselineGrid)")));
    }
    let on = |key: &str| match members.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(bad(id, format!("`guides.{key}` must be a boolean"))),
    };
    Ok(PrintedGuides { rulers: on("rulers")?, baseline_grid: on("baselineGrid")? })
}

/// `layers` as the Print dialog names it.
pub(super) fn layers_label(layers: LayerSet) -> &'static str {
    match layers {
        LayerSet::VisiblePrintable => "Visible & Printable Layers",
        LayerSet::Visible => "Visible Layers",
        LayerSet::All => "All Layers",
    }
}
