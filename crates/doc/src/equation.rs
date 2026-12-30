//! The source of an equation drawn by an embedded SVG.

use serde::{Deserialize, Serialize};

/// An equation as InDesign 20 and later store it: MathML, and the settings its Math Expressions
/// panel keeps. The asset it belongs to holds its drawing: InDesign's own, or ours for
/// MathML tagged in a story.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EquationSource {
    /// The `<math>` element, exactly as the file had it.
    pub mathml: String,
    /// The file held it as a placed SVG marked as an equation, not as a math object.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub placed_svg: bool,
    /// Type size in points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// Colour as three 0–255 numbers, as written in the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rgb: Option<String>,
    /// The swatch that colours it instead of `rgb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swatch: Option<String>,
    /// Tint in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<f64>,
    /// The height the file records beside the drawing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_height: Option<f64>,
}
