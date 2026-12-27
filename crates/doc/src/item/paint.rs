use super::{Deserialize, Point, Rect, Serialize};

/// Fill: a swatch reference and tint (InDesign fills always go through swatches or unnamed colours).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Fill {
    pub swatch: String,
    pub tint: f32,
    /// Gradient angle (degrees) and length override for gradient swatches (`None` = fit to bounds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient_angle: Option<f64>,
    /// Gradient Swatch tool vector in the item's own space: start and end of a linear gradient,
    /// centre and radius point of a radial one (`None` = fit to bounds at `gradient_angle`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient_vector: Option<[f64; 4]>,
    /// A radial gradient's ellipse height over its width (`None` = the object's box, as InDesign
    /// stretches a radial gradient). A pasted SVG gradient keeps the ellipse it was drawn with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radial_aspect: Option<f64>,
    pub overprint: bool,
}

impl Default for Fill {
    fn default() -> Self {
        Fill::none()
    }
}

impl Fill {
    /// The proportions a stored [`Fill::radial_aspect`] may take: a finite ratio of at least
    /// `1e-6` and at most `1e6`. Anything else is ignored and the box's proportions are used.
    pub const RADIAL_ASPECT_RANGE: std::ops::RangeInclusive<f64> = 1e-6..=1e6;

    /// Whether `k` is an ellipse height over width [`Fill::radial_ellipse`] takes as it is: the
    /// one cut-off for what a document stores and what a paste may store.
    pub fn is_usable_radial_aspect(k: f64) -> bool {
        Self::RADIAL_ASPECT_RANGE.contains(&k)
    }

    /// A radial gradient's ellipse on an object whose bounds (in its own space) are `b`: centre and
    /// horizontal and vertical radii. As in InDesign, a radial gradient stretches with the object's
    /// box: by default it's centred and reaches the box's sides (an ellipse in a non-square box);
    /// with a Gradient Swatch tool vector it's centred at the vector's start, and the vector's
    /// length, measured with the box made square, sets its size. A [`Fill::radial_aspect`] takes the
    /// box's place for the ellipse's proportions, when [`Fill::is_usable_radial_aspect`].
    pub fn radial_ellipse(&self, b: designcraft_geom::Rect) -> (designcraft_geom::Point, f64, f64) {
        let box_aspect = if b.width() > 1e-9 && b.height() > 1e-9 { b.height() / b.width() } else { 1.0 };
        // A document is input too: a nonsense aspect (not finite, or so extreme that a radius
        // overflows) falls back to the box's.
        let k = self.radial_aspect.filter(|k| Self::is_usable_radial_aspect(*k)).unwrap_or(box_aspect);
        match self.gradient_vector {
            Some([x0, y0, x1, y1]) => {
                let r = designcraft_geom::Vec2::new(x1 - x0, (y1 - y0) / k).hypot();
                (designcraft_geom::Point::new(x0, y0), r, r * k)
            }
            // A box with no width or height (a straight line's) has no ellipse: a circle across
            // its length.
            None if b.width() <= 1e-9 || b.height() <= 1e-9 => {
                let r = b.width().max(b.height()).max(1e-3) / 2.0;
                (b.center(), r, r)
            }
            // Fitted to the box: the box's own proportions, or the paint's.
            None => (b.center(), b.width() / 2.0, b.width() / 2.0 * k),
        }
    }

    /// A linear gradient's axis on an object whose bounds (in its own space) are `b`: the
    /// Gradient Swatch tool's vector, or the box's extent along the gradient's angle through its
    /// centre. A box with no extent along that angle (a straight line, across it) takes its longer
    /// side.
    pub fn linear_axis(&self, b: Rect) -> (Point, Point) {
        if let Some([x0, y0, x1, y1]) = self.gradient_vector {
            return (Point::new(x0, y0), Point::new(x1, y1));
        }
        let a = self.gradient_angle.unwrap_or(0.0).to_radians();
        let half = (b.width() * a.cos().abs() + b.height() * a.sin().abs()) / 2.0;
        let half = if half > 1e-9 { half } else { b.width().max(b.height()).max(1e-3) / 2.0 };
        let d = designcraft_geom::Vec2::new(a.cos(), -a.sin()) * half;
        (b.center() - d, b.center() + d)
    }

    pub fn none() -> Self {
        Fill {
            swatch: designcraft_color::swatch::NONE.into(),
            tint: 1.0,
            gradient_angle: None,
            gradient_vector: None,
            radial_aspect: None,
            overprint: false,
        }
    }
    pub fn swatch(name: &str) -> Self {
        Fill { swatch: name.into(), ..Fill::none() }
    }
    pub fn is_none(&self) -> bool {
        self.swatch == designcraft_color::swatch::NONE
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StrokeAlign {
    #[default]
    Center,
    Inside,
    Outside,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Projecting,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// The shortest non-zero dash or gap a command accepts, in points.
pub const MIN_DASH: f64 = 0.1;

/// The longest dash or gap a command accepts, in points.
pub const MAX_DASH: f64 = 10_000.0;

/// The most lengths a dash pattern holds.
pub const MAX_DASH_ENTRIES: usize = 64;

/// The most pattern repeats a renderer expands along one path; finer patterns draw solid.
pub const MAX_DASH_PERIODS: f64 = 20_000.0;

/// An upper bound of the length of `bp`: the length of its control polygon.
pub fn path_length_bound(bp: &designcraft_geom::BezPath) -> f64 {
    use designcraft_geom::PathSeg;
    bp.segments()
        .map(|s| match s {
            PathSeg::Line(l) => l.p0.distance(l.p1),
            PathSeg::Quad(q) => q.p0.distance(q.p1) + q.p1.distance(q.p2),
            PathSeg::Cubic(c) => c.p0.distance(c.p1) + c.p1.distance(c.p2) + c.p2.distance(c.p3),
        })
        .sum()
}

/// Stroke types (Stroke panel → Type). Dash/gap arrays are in points.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum StrokeType {
    #[default]
    Solid,
    Dashed {
        pattern: Vec<f64>,
    },
    Dotted,
    ThickThin,
    ThinThick,
    ThinThin,
    ThickThick,
    ThinThickThin,
    ThickThinThick,
    Wavy,
    Hashed,
    /// A custom striped stroke: bands (start, width) as fractions of the weight from the left edge.
    Stripes {
        bands: Vec<(f64, f64)>,
    },
    /// A named stroke style of the document (Stroke Styles), by name.
    Style {
        name: String,
    },
}

impl StrokeType {
    pub fn label(&self) -> &'static str {
        match self {
            StrokeType::Solid => "Solid",
            StrokeType::Dashed { .. } => "Dashed",
            StrokeType::Dotted => "Dotted",
            StrokeType::ThickThin => "Thick - Thin",
            StrokeType::ThinThick => "Thin - Thick",
            StrokeType::ThinThin => "Thin - Thin",
            StrokeType::ThickThick => "Thick - Thick",
            StrokeType::ThinThickThin => "Thin - Thick - Thin",
            StrokeType::ThickThinThick => "Thick - Thin - Thick",
            StrokeType::Wavy => "Wavy",
            StrokeType::Hashed => "Straight Hash",
            StrokeType::Stripes { .. } => "Stripes",
            StrokeType::Style { .. } => "Custom",
        }
    }

    /// Whether `pattern` is a dash pattern commands accept: 1 to [`MAX_DASH_ENTRIES`] lengths,
    /// each 0 or from [`MIN_DASH`] to [`MAX_DASH`] points, not all 0.
    pub fn valid_dash_pattern(pattern: &[f64]) -> bool {
        !pattern.is_empty()
            && pattern.len() <= MAX_DASH_ENTRIES
            && pattern.iter().all(|x| *x == 0.0 || (MIN_DASH..=MAX_DASH).contains(x))
            && pattern.iter().any(|x| *x > 0.0)
    }

    /// Whether a renderer may expand `pattern` along a path at most `length` points long: at
    /// most [`MAX_DASH_ENTRIES`] finite, non-negative lengths that repeat at most
    /// [`MAX_DASH_PERIODS`] times. Otherwise the stroke draws solid, so a degenerate pattern
    /// from a file can't stall rendering.
    pub fn expandable_dashes(pattern: &[f64], length: f64) -> bool {
        let period: f64 = pattern.iter().sum();
        pattern.len() <= MAX_DASH_ENTRIES
            && pattern.iter().all(|x| x.is_finite() && *x >= 0.0)
            && period > 0.0
            && length.is_finite()
            && length / period <= MAX_DASH_PERIODS
    }

    /// The dash pattern to draw for a dashed stroke `weight` points wide, or `None` for a type
    /// that is not dashed.
    ///
    /// A dashed stroke with no pattern of its own is drawn three weights on, two off: that is
    /// what `type: "dashed"` on a table cell stroke and a dashed paragraph border have always
    /// resolved to, and it is the only pattern an IDML `StrokeStyle/$ID/Dashed` carries (the
    /// built-in dashed styles name no array). Without it such a stroke drew solid (#1467).
    pub fn dashes(&self, weight: f64) -> Option<Vec<f64>> {
        let StrokeType::Dashed { pattern } = self else { return None };
        let kept: Vec<f64> = pattern.iter().copied().filter(|v| v.is_finite() && *v >= 0.0).collect();
        // No pattern at all (or only zeros, which no command accepts and only a file can carry):
        // the dashes come from the weight. A pattern that is there but degenerate is left alone,
        // so [`StrokeType::expandable_dashes`] still draws it solid rather than expanding 10^8
        // dashes along an edge.
        if kept.iter().all(|v| *v == 0.0) {
            let w = weight.max(1.0);
            return Some(vec![w * 3.0, w * 2.0]);
        }
        Some(kept)
    }

    /// The bands of a striped type (start, width as fractions of the weight).
    pub fn bands(&self) -> Option<Vec<(f64, f64)>> {
        Some(match self {
            StrokeType::ThickThin => vec![(0.0, 0.5), (0.75, 0.25)],
            StrokeType::ThinThick => vec![(0.0, 0.25), (0.5, 0.5)],
            StrokeType::ThinThin => vec![(0.0, 1.0 / 3.0), (2.0 / 3.0, 1.0 / 3.0)],
            StrokeType::ThickThick => vec![(0.0, 0.4), (0.6, 0.4)],
            StrokeType::ThinThickThin => vec![(0.0, 0.2), (0.35, 0.3), (0.8, 0.2)],
            StrokeType::ThickThinThick => vec![(0.0, 0.35), (0.45, 0.1), (0.65, 0.35)],
            StrokeType::Stripes { bands } => bands.clone(),
            _ => return None,
        })
    }

    /// The filled area for types drawn as fills (stripes, wavy, hash); `None` for solid, dashed
    /// and dotted strokes (and unresolved named styles).
    pub fn outline(&self, bp: &designcraft_geom::BezPath, weight: f64, tol: f64) -> Option<designcraft_geom::BezPath> {
        use designcraft_geom::stroke_style as ss;
        match self {
            StrokeType::Wavy => Some(ss::wavy(bp, weight, tol)),
            StrokeType::Hashed => Some(ss::hashed(bp, weight, tol)),
            t => t.bands().map(|b| ss::stripes(bp, weight, &b, tol)),
        }
    }
}

/// A named custom stroke style (Stroke Styles dialog): dashes, dots or stripes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrokeStyleDef {
    pub name: String,
    pub kind: StrokeType,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Arrowhead {
    #[default]
    None,
    SimpleWide,
    Simple,
    Triangle,
    TriangleWide,
    Barbed,
    Curved,
    Circle,
    CircleSolid,
    Square,
    SquareSolid,
    Bar,
}

impl Arrowhead {
    pub const ALL: [Arrowhead; 12] = [
        Arrowhead::None,
        Arrowhead::Simple,
        Arrowhead::SimpleWide,
        Arrowhead::Triangle,
        Arrowhead::TriangleWide,
        Arrowhead::Barbed,
        Arrowhead::Curved,
        Arrowhead::Circle,
        Arrowhead::CircleSolid,
        Arrowhead::Square,
        Arrowhead::SquareSolid,
        Arrowhead::Bar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Arrowhead::None => "None",
            Arrowhead::Simple => "Simple",
            Arrowhead::SimpleWide => "Simple - Wide",
            Arrowhead::Triangle => "Triangle",
            Arrowhead::TriangleWide => "Triangle - Wide",
            Arrowhead::Barbed => "Barbed",
            Arrowhead::Curved => "Curved",
            Arrowhead::Circle => "Circle",
            Arrowhead::CircleSolid => "Circle - Solid",
            Arrowhead::Square => "Square",
            Arrowhead::SquareSolid => "Square - Solid",
            Arrowhead::Bar => "Bar",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stroke {
    pub swatch: String,
    pub tint: f32,
    pub weight: f64,
    #[serde(rename = "type")]
    pub kind: StrokeType,
    pub align: StrokeAlign,
    pub cap: Cap,
    pub join: Join,
    pub miter_limit: f64,
    pub start: Arrowhead,
    pub end: Arrowhead,
    /// Gap colour for dashed/striped strokes.
    pub gap_swatch: String,
    pub gap_tint: f32,
    pub overprint: bool,
    /// Overprint Gap (Attributes panel).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gap_overprint: bool,
    /// A gradient swatch's angle on the stroke, as [`Fill::gradient_angle`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient_angle: Option<f64>,
    /// The Gradient Swatch tool's vector on the stroke, as [`Fill::gradient_vector`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient_vector: Option<[f64; 4]>,
    /// A radial gradient's ellipse proportions on the stroke, as [`Fill::radial_aspect`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radial_aspect: Option<f64>,
}

impl Default for Stroke {
    /// InDesign's default for drawn shapes: 1 pt black.
    fn default() -> Self {
        Stroke {
            swatch: designcraft_color::swatch::BLACK.into(),
            tint: 1.0,
            weight: 1.0,
            kind: StrokeType::Solid,
            align: StrokeAlign::Center,
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.0,
            start: Arrowhead::None,
            end: Arrowhead::None,
            gap_swatch: designcraft_color::swatch::NONE.into(),
            gap_tint: 1.0,
            overprint: false,
            gap_overprint: false,
            gradient_angle: None,
            gradient_vector: None,
            radial_aspect: None,
        }
    }
}

impl Stroke {
    /// The stroke's paint (swatch, tint and gradient geometry) as a fill, to paint it the same way:
    /// a gradient swatch on a stroke runs across the object's box as on its fill.
    pub fn as_fill(&self) -> Fill {
        Fill {
            swatch: self.swatch.clone(),
            tint: self.tint,
            gradient_angle: self.gradient_angle,
            gradient_vector: self.gradient_vector,
            radial_aspect: self.radial_aspect,
            overprint: self.overprint,
        }
    }

    /// How far the painted stroke can reach beyond the path (arrowheads reach further).
    pub fn extent(&self) -> f64 {
        if self.start == Arrowhead::None && self.end == Arrowhead::None { self.weight } else { self.weight.max(0.5) * 5.5 }
    }

    pub fn none() -> Self {
        Stroke { swatch: designcraft_color::swatch::NONE.into(), ..Stroke::default() }
    }
    pub fn is_none(&self) -> bool {
        self.swatch == designcraft_color::swatch::NONE || self.weight <= 0.0
    }
}

/// A dashed stroke with no pattern of its own — an IDML `StrokeStyle/$ID/Dashed`, or
/// `type: "dashed"` with no array — dashes by its weight instead of drawing solid (#1467).
#[test]
fn a_dashed_stroke_without_a_pattern_dashes_by_its_weight() {
    let dashed = |p: Vec<f64>| StrokeType::Dashed { pattern: p };
    assert_eq!(dashed(vec![]).dashes(1.0), Some(vec![3.0, 2.0]));
    assert_eq!(dashed(vec![]).dashes(4.0), Some(vec![12.0, 8.0]));
    // A hairline still dashes visibly: the weight counts as at least a point.
    assert_eq!(dashed(vec![]).dashes(0.25), Some(vec![3.0, 2.0]));
    // Only zeros is nothing specified too (no command accepts such a pattern).
    assert_eq!(dashed(vec![0.0, 0.0]).dashes(2.0), Some(vec![6.0, 4.0]));
    // A pattern of its own is kept, as are the entries of a degenerate one, which
    // `expandable_dashes` then refuses so that it draws solid rather than expanding forever.
    assert_eq!(dashed(vec![6.0, 3.0]).dashes(2.0), Some(vec![6.0, 3.0]));
    assert_eq!(dashed(vec![1e-6, 1e-6]).dashes(2.0), Some(vec![1e-6, 1e-6]));
    assert!(!StrokeType::expandable_dashes(&[1e-6, 1e-6], 200.0));
    // Negative and non-finite entries are dropped, as every drawing site did before.
    assert_eq!(dashed(vec![6.0, -1.0, f64::NAN, 3.0]).dashes(1.0), Some(vec![6.0, 3.0]));
    // Nothing else has dashes.
    assert_eq!(StrokeType::Solid.dashes(1.0), None);
    assert_eq!(StrokeType::Dotted.dashes(1.0), None);
    assert_eq!(StrokeType::Style { name: "x".into() }.dashes(1.0), None);
}
