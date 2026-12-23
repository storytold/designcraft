//! The built-in PDF presets (`preset` of `file.exportPdf`, `file.print`, `book.exportPdf` and
//! `file.package`'s `pdf`; listed by `file.pdfPresets`). The Export PDF and Package dialogs read
//! the same table.

use designcraft_doc::OutputParams;
use serde_json::{Value, json};

/// One built-in preset: what sets it apart from the others.
struct Preset {
    name: &'static str,
    standard: &'static str,
    /// Crop and bleed marks.
    marks: bool,
    /// Screen and Email: screen resolutions, JPEG at low quality, every colour converted to sRGB.
    screen: bool,
    /// The flattener preset, for PDF/X-1a and PDF/X-3; the others keep transparency live.
    flatten: Option<&'static str>,
}

const PRESETS: [Preset; 7] = [
    Preset { name: "Desktop Printing", standard: "none", marks: false, screen: false, flatten: None },
    Preset { name: "Commercial Printing", standard: "none", marks: true, screen: false, flatten: None },
    Preset { name: "Screen and Email", standard: "none", marks: false, screen: true, flatten: None },
    Preset { name: "PDF/X-1a:2003", standard: "x1a", marks: true, screen: false, flatten: Some("high") },
    Preset { name: "PDF/X-3:2002", standard: "x3", marks: true, screen: false, flatten: Some("high") },
    Preset { name: "PDF/X-4", standard: "x4", marks: true, screen: false, flatten: None },
    Preset { name: "PDF/A-2b", standard: "a2b", marks: false, screen: false, flatten: None },
];

impl Preset {
    /// The preset's `file.exportPdf` parameters. Colour and grey images are downsampled bicubic
    /// to 300 ppi above 450 with automatic compression at maximum quality, monochrome to 1200 ppi
    /// above 1800; Screen and Email downsamples to 100 ppi above 150 with JPEG at low quality,
    /// monochrome to 300 above 450. Numbers are floats, as the Export PDF dialog sends them.
    fn params(&self) -> OutputParams {
        let (ppi, mono_ppi, codec, quality) = if self.screen { (100.0, 300.0, "jpeg", "low") } else { (300.0, 1200.0, "auto", "maximum") };
        let class = json!({"downsample": "bicubic", "ppi": ppi, "abovePpi": ppi * 1.5, "compression": codec, "quality": quality});
        let mut params = json!({
            "standard": self.standard,
            "compression": {
                "color": class,
                "gray": class,
                "mono": {"downsample": "bicubic", "ppi": mono_ppi, "abovePpi": mono_ppi * 1.5, "compression": "zip"},
            },
            "spreads": false,
            "bleed": true,
            "tagged": true,
            "marks": {"crop": self.marks, "bleed": self.marks, "pageInfo": false, "weight": 0.25, "offset": 6.0},
            "flatten": self.flatten.map_or(json!(false), |f| json!(f)),
        });
        if self.screen {
            params["output"] = json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB});
        }
        OutputParams(params.as_object().cloned().unwrap_or_default())
    }
}

/// The built-in PDF presets with their parameters, in the order the Export PDF dialog lists them.
pub fn pdf_presets() -> Vec<(&'static str, OutputParams)> {
    PRESETS.iter().map(|p| (p.name, p.params())).collect()
}

/// The parameters of the built-in PDF preset `name`, matched without case.
pub fn pdf_preset(name: &str) -> Option<OutputParams> {
    PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(Preset::params)
}

/// The names of the built-in presets, for a refusal.
pub(super) fn preset_names() -> String {
    PRESETS.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")
}

/// `file.pdfPresets`: `{presets: [{name, settings}]}`.
pub(super) fn presets_value() -> Value {
    let presets: Vec<Value> = pdf_presets().into_iter().map(|(name, p)| json!({"name": name, "settings": Value::Object(p.0)})).collect();
    json!({"presets": presets})
}
