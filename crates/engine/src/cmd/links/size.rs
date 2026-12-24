//! The size rule of a relink: how each placement takes the natural size of the file its graphic
//! is relinked to. Relink, Relink to Folder, Relink to Files and Find Missing Links apply it in
//! the same edit as the relink; Update doesn't (it reads a new version of the same file).

use std::collections::{BTreeMap, BTreeSet};

use designcraft_doc::assets::GraphicBox;
use designcraft_doc::{AssetId, Document, Fitting, Graphic};
use designcraft_geom::{Affine, Rect};
use serde_json::Value;

use crate::{Result, Session};

/// Whether a relink fits the new graphic into the old one's box: the command's
/// `preserveDimensions`, else the preference (Preferences › File Handling › Relink Preserves
/// Image Dimensions).
pub(crate) fn preserve_param(s: &Session, p: &Value) -> bool {
    p.get("preserveDimensions").and_then(Value::as_bool).unwrap_or(s.prefs.relink_preserves_dimensions)
}

/// Applies the size rule ([`resize`]) to every placement of the assets of `natural`, each with
/// its asset's new natural size in points, in one walk of the document. Fails, changing nothing,
/// when a placement nests too deeply to be reached (`cmd` names the command in the error).
pub(crate) fn apply_size_rule(d: &mut Document, natural: &BTreeMap<AssetId, (f64, f64)>, preserve: bool, cmd: &str) -> Result<()> {
    let aids: BTreeSet<AssetId> = natural.keys().copied().collect();
    let reached = d.graphics_of_mut(&aids, &mut |g, frame| {
        if let Some(&n) = natural.get(&g.asset) {
            resize(g, frame, n, preserve);
        }
    });
    if reached { Ok(()) } else { Err(super::too_deep(cmd)) }
}

/// The size rule for one placement `g`, whose transform maps into `frame`, relinked to a file of
/// natural size `natural` (points):
/// - a frame that fits its content (`auto_fit`) fits the new graphic again, whatever `preserve`;
/// - else with `preserve` the new graphic fits the old graphic's box, centred, without distortion,
///   keeping its rotation, skew and flip;
/// - else it keeps its transform: its scale, rotation and top-left corner; the frame crops it.
///
/// A size that isn't finite and positive (video and sound have none) leaves the placement as it
/// is, as does a result outside finite geometry. The frame, the crop amounts and the reference
/// point never change.
pub(crate) fn resize(g: &mut Graphic, frame: GraphicBox, natural: (f64, f64), preserve: bool) {
    let positive = |(w, h): (f64, f64)| w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0;
    let (old, (nw, nh)) = (g.size, natural);
    if !positive(old) || !positive(natural) {
        return;
    }
    let fitted = match g.auto_fit {
        Fitting::None => None,
        mode => Graphic { size: natural, ..g.clone() }.fitted(frame.for_natural(natural), mode),
    };
    let xf = fitted.unwrap_or_else(|| {
        if !preserve {
            return g.xf;
        }
        let (ow, oh) = old;
        let k = (ow / nw).min(oh / nh);
        g.xf * Affine::translate(((ow - nw * k) / 2.0, (oh - nh * k) / 2.0)) * Affine::scale(k)
    });
    let placed = xf.transform_rect_bbox(Rect::new(0.0, 0.0, nw, nh));
    let finite = xf.as_coeffs().iter().chain(&[placed.x0, placed.y0, placed.x1, placed.y1]).all(|c| c.is_finite());
    if finite {
        g.size = natural;
        g.xf = xf;
    }
}
