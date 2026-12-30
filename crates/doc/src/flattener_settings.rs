//! [`FlattenerSettings`]: how transparent artwork becomes opaque artwork on output.

use serde::{Deserialize, Serialize};

/// The settings one flattening is asked for. The exporter applies [`Self::gradient_ppi`] and warns
/// about the others. Out-of-range values are refused by [`FlattenerSettings::check`],
/// never clamped, so a typo in a script doesn't change the output unnoticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FlattenerSettings {
    /// How much of the overlapping artwork stays vector, 0 to 100 ([`Self::max_regions`]).
    pub raster_vector_balance: u32,
    /// Resolution of rasterised regions that no gradient reaches.
    pub line_art_ppi: u32,
    /// Resolution of rasterised regions that a gradient, mesh or function shading reaches.
    pub gradient_ppi: u32,
    /// Outline all text on a page with transparency, also where nothing overlaps it.
    pub outline_text: bool,
    /// Outline all strokes on a page with transparency.
    pub outline_strokes: bool,
    /// Clip a rasterised region's picture to the region's outline. Off, the picture fills the
    /// region's bounding rectangle and replaces the vector artwork inside it.
    pub clip_complex_regions: bool,
}

impl Default for FlattenerSettings {
    fn default() -> Self {
        Self {
            raster_vector_balance: 75,
            line_art_ppi: 300,
            gradient_ppi: 150,
            outline_text: false,
            outline_strokes: false,
            clip_complex_regions: true,
        }
    }
}

impl FlattenerSettings {
    pub const MIN_PPI: u32 = 36;
    pub const MAX_PPI: u32 = 2400;

    /// Both resolutions at `ppi`, rounded and brought into range, and the rest at the defaults:
    /// what a plain number in `flatten` means.
    pub fn from_ppi(ppi: f64) -> Self {
        // `as` saturates and turns NaN into 0, which the clamp then raises.
        let ppi = (ppi.round() as u32).clamp(Self::MIN_PPI, Self::MAX_PPI);
        Self { line_art_ppi: ppi, gradient_ppi: ppi, ..Self::default() }
    }

    /// Refuses the first field that is out of range, by its JSON name.
    pub fn check(&self) -> Result<(), String> {
        if self.raster_vector_balance > 100 {
            return Err("`rasterVectorBalance`: 0 to 100".into());
        }
        for (name, ppi) in [("lineArtPpi", self.line_art_ppi), ("gradientPpi", self.gradient_ppi)] {
            if !(Self::MIN_PPI..=Self::MAX_PPI).contains(&ppi) {
                return Err(format!("`{name}`: {} to {}", Self::MIN_PPI, Self::MAX_PPI));
            }
        }
        Ok(())
    }

    /// The most regions one group of overlapping objects may be cut into; a group that needs
    /// more is rasterised whole. 0 rasterises every transparent group.
    pub fn max_regions(&self) -> usize {
        match self.raster_vector_balance.min(100) {
            0 => 0,
            b => 10_f64.powf(f64::from(b) / 20.0).round() as usize,
        }
    }
}
