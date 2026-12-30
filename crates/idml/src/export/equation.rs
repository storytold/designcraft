//! Equations that came from a file, written as they were read: a `MathObject`, or an SVG marked as
//! an equation.

use designcraft_doc::{Asset, Document, EquationSource, Fitting, Item};
use designcraft_geom::Rect;

use super::common::{p, with_props};
use super::{El, Ex, num};
use crate::DOM_VERSION;

/// The first version whose files hold equations.
const EQUATION_DOM_VERSION: &str = "20.0";

/// An equation's drawing and source.
pub(super) type MathObject<'a> = (&'a Asset, &'a EquationSource);

/// The equation the graphic frame `it` shows, when a `MathObject` can hold it: that element has no
/// transform, crop, clipping or look of its own, its drawing spans the frame.
pub(super) fn math_object<'a>(d: &'a Document, it: &Item) -> Option<MathObject<'a>> {
    let g = it.graphic()?;
    let asset = d.assets.get(&g.asset)?;
    let source = asset.equation().filter(|e| !e.placed_svg)?;
    let frame = it.path.bounds()?;
    let c = g.xf.as_coeffs();
    let upright = c[0] > 0.0 && c[3] > 0.0 && c[1].abs() < 1e-6 && c[2].abs() < 1e-6;
    let drawn = g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
    let spans = [drawn.x0 - frame.x0, drawn.y0 - frame.y0, drawn.x1 - frame.x1, drawn.y1 - frame.y1].iter().all(|d| d.abs() < 0.01);
    let plain = g.auto_fit == Fitting::None
        && g.fit_align == 4
        && g.crop == [0.0; 4]
        && g.clip.is_none()
        && g.color.is_none()
        && g.layer_options.is_none()
        && g.fill.is_none()
        && g.wrap.is_default()
        && g.transparency.is_default();
    (upright && spans && plain).then_some((asset, source))
}

impl Ex<'_> {
    pub(super) fn math_object_el(&mut self, asset: &Asset, source: &EquationSource) -> El {
        let mut el = El::new("MathObject").attr("Self", self.fresh());
        self.equation_attrs(&mut el, source);
        let drawing = asset.output_bytes().ok().and_then(|out| String::from_utf8(out.bytes.to_vec()).ok()).filter(|s| !s.is_empty());
        match drawing {
            Some(svg) => {
                self.embedded = self.embedded.saturating_add(svg.len());
                let mut json = serde_json::Map::new();
                if let Some(h) = source.drawing_height {
                    json.insert("height".into(), h.into());
                }
                json.insert("svg_str".into(), svg.into());
                el.set("MathmlSvgData", serde_json::Value::Object(json));
            }
            None => self.warnings.push(format!("equation {}: its drawing can't be read, so only its MathML is written", asset.name)),
        }
        with_props(el, vec![self.equation_swatch(source)])
    }

    /// The property that goes with [`Self::equation_attrs`].
    pub(super) fn equation_swatch(&self, source: &EquationSource) -> El {
        match source.swatch.as_ref().and_then(|s| self.swatch_ids.get(s)) {
            Some(id) => p("AppliedMathMLSwatch", "object", id.clone()),
            None => p("AppliedMathMLSwatch", "enumeration", "Nothing"),
        }
    }

    /// Marks `el` as drawing the equation of `source`, and the package as of a version that has
    /// the mark.
    pub(super) fn equation_attrs(&mut self, el: &mut El, source: &EquationSource) {
        self.has_equations = true;
        el.set("IsMathMLObject", "true");
        if let Some(v) = source.font_size {
            el.set("AppliedMathMLFontSize", num(v));
        }
        if let Some(v) = &source.rgb {
            el.set("AppliedMathMLRgbColor", v);
        }
        if let Some(v) = source.tint {
            el.set("TintValue", num(v));
        }
        el.set("MathMLDescription", &source.mathml);
    }
}

/// Gives every part the version that has equations; a package without them keeps the older one,
/// which more versions open.
pub(super) fn raise_version(parts: &mut [(String, Vec<u8>)]) {
    let old = format!("DOMVersion=\"{DOM_VERSION}\"");
    let new = format!("DOMVersion=\"{EQUATION_DOM_VERSION}\"");
    for (name, bytes) in parts {
        // The root's own attribute comes before any text of the document's.
        if !name.starts_with("META-INF/")
            && let Some(at) = bytes.windows(old.len()).position(|w| w == old.as_bytes())
        {
            bytes.splice(at..at + old.len(), new.bytes());
        }
    }
}
