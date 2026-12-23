use super::*;

pub(super) enum TagEntry {
    Story(designcraft_doc::StoryId),
    Figure(TagGroup),
}

pub(crate) fn tf(a: Affine) -> Transform {
    let c = a.as_coeffs();
    Transform::from_row(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32, c[4] as f32, c[5] as f32)
}

pub(crate) fn to_path(bp: &BezPath) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for el in bp.elements() {
        match *el {
            PathEl::MoveTo(p) => pb.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => pb.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(a, p) => pb.quad_to(a.x as f32, a.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(a, b, p) => pb.cubic_to(a.x as f32, a.y as f32, b.x as f32, b.y as f32, p.x as f32, p.y as f32),
            PathEl::ClosePath => pb.close(),
        }
    }
    pb.finish()
}

pub(crate) fn norm(v: f32) -> NormalizedF32 {
    NormalizedF32::new(if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 }).unwrap_or(NormalizedF32::ONE)
}

pub(crate) fn q(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A process colour as this export writes it: into the Output destination when it converts,
/// CMYK as RGB for PDF/A.
pub(crate) fn regular(c: &Color, out: ColorOut<'_>) -> krilla::color::RegularColor {
    use krilla::color::RegularColor as R;
    let c = &out.resolve(c);
    if out.rgb_only && matches!(c, Color::Cmyk { .. }) {
        let [r, g, b] = c.to_rgb();
        return R::Rgb(rgb::Color::new(q(r), q(g), q(b)));
    }
    match *c {
        Color::Rgb { r, g, b } => R::Rgb(rgb::Color::new(q(r), q(g), q(b))),
        Color::Cmyk { c, m, y, k } => R::Cmyk(cmyk::Color::new(q(c), q(m), q(y), q(k))),
        // DesignCraft grey is ink coverage (0 = white); PDF DeviceGray is lightness.
        Color::Gray { k } => R::Luma(luma::Color::new(q(1.0 - k))),
    }
}

/// A process colour in its own device space (CMYK → DeviceCMYK, RGB → DeviceRGB, Gray → DeviceGray).
/// `out` converts RGB to the Output destination's CMYK, or CMYK to RGB (PDF/A without a CMYK
/// output profile).
pub(crate) fn device(c: &Color, out: ColorOut<'_>) -> krilla::color::Color {
    match regular(c, out) {
        krilla::color::RegularColor::Rgb(v) => v.into(),
        krilla::color::RegularColor::Cmyk(v) => v.into(),
        krilla::color::RegularColor::Luma(v) => v.into(),
    }
}

/// `[Registration]` prints on every plate: `/Separation /All`; into sRGB, which has no plates,
/// all four inks as RGB.
pub(crate) fn registration(tint: f32, out: ColorOut<'_>) -> krilla::color::Color {
    use krilla::color::separation::{Color as SepColor, SeparationColorant, SeparationSpace};
    if out.srgb {
        let t = if tint.is_finite() { tint.clamp(0.0, 1.0) } else { 1.0 };
        return device(&Color::cmyk(t, t, t, t), out);
    }
    // All four inks at 100 % whatever the destination: no conversion.
    let alt = regular(&Color::cmyk(1.0, 1.0, 1.0, 1.0), ColorOut { to_cmyk: None, ..out });
    SepColor::new(q(tint), SeparationSpace::new(SeparationColorant::AllColorants, alt)).into()
}

pub(super) fn blend(b: DcBlend) -> krilla::blend::BlendMode {
    use krilla::blend::BlendMode as K;
    match b {
        DcBlend::Normal => K::Normal,
        DcBlend::Darken => K::Darken,
        DcBlend::Multiply => K::Multiply,
        DcBlend::ColorBurn => K::ColorBurn,
        DcBlend::Lighten => K::Lighten,
        DcBlend::Screen => K::Screen,
        DcBlend::ColorDodge => K::ColorDodge,
        DcBlend::Overlay => K::Overlay,
        DcBlend::SoftLight => K::SoftLight,
        DcBlend::HardLight => K::HardLight,
        DcBlend::Difference => K::Difference,
        DcBlend::Exclusion => K::Exclusion,
        DcBlend::Hue => K::Hue,
        DcBlend::Saturation => K::Saturation,
        DcBlend::Color => K::Color,
        DcBlend::Luminosity => K::Luminosity,
    }
}

pub(super) fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// How far past the page's edge a clip that reaches it stops, in points. A viewer crops the page
/// at its edge itself, to whole pixels, and paints the paper under it the same way; a clip exactly
/// at the edge is drawn smoothed, so where the edge falls inside a pixel (the right edge of a
/// landscape page shown full screen) the paper shows through it as a light line.
pub(super) const EDGE_OUTSET: f64 = 6.0;

/// `bp` as an upright rectangle, if it is one: one closed run of straight sides, horizontal and
/// vertical in turn, through the corners of its bounds.
pub(super) fn upright_rect(bp: &BezPath) -> Option<Rect> {
    let bounds = bp.bounding_box();
    let at_corner = |p: designcraft_geom::kurbo::Point| {
        ((p.x - bounds.x0).abs() < 1e-6 || (p.x - bounds.x1).abs() < 1e-6) && ((p.y - bounds.y0).abs() < 1e-6 || (p.y - bounds.y1).abs() < 1e-6)
    };
    let (mut first, mut last, mut sides) = (None, None, 0usize);
    let mut level = None;
    for el in bp.elements() {
        match *el {
            PathEl::MoveTo(p) if first.is_none() => {
                first = Some(p);
                last = Some(p);
            }
            PathEl::LineTo(p) => {
                let q = last?;
                let (across, along) = ((p.x - q.x).abs() > 1e-6, (p.y - q.y).abs() > 1e-6);
                // A side after one of the same direction goes back over it.
                if !at_corner(p) || (across && along) || ((across || along) && level.replace(across) == Some(across)) {
                    return None;
                }
                last = Some(p);
                sides += usize::from(across || along);
            }
            PathEl::ClosePath => {}
            _ => return None,
        }
    }
    let (first, last) = (first?, last?);
    let closes = (first.x - last.x).abs() < 1e-6 || (first.y - last.y).abs() < 1e-6;
    (at_corner(first) && closes && (3..=4).contains(&sides) && bounds.width() > 0.0 && bounds.height() > 0.0).then_some(bounds)
}

pub(crate) fn solid_fill(c: krilla::color::Color, opacity: f32) -> Fill {
    Fill { paint: c.into(), opacity: norm(opacity), rule: FillRule::NonZero }
}

impl Exporter<'_> {
    /// How this export writes colours (Output conversion, PDF/A's RGB).
    pub(crate) fn color_out(&self) -> ColorOut<'_> {
        ColorOut { rgb_only: self.rgb_only, srgb: self.srgb, to_cmyk: self.to_cmyk.as_deref() }
    }

    /// A print document, or a PDF/X file (whose output intent is CMYK).
    pub(crate) fn for_print(&self) -> bool {
        self.doc.settings.intent == designcraft_doc::Intent::Print || self.opts.standard.is_pdfx()
    }

    /// Whether a paint overprints: its own attribute, or 100% [Black] when Preferences ›
    /// Appearance of Black overprints it (not in PDF/A, whose RGB output has no overprint).
    pub(crate) fn overprints(&self, swatch: &str, tint: f32, flag: bool) -> bool {
        flag || (!self.rgb_only && self.doc.settings.overprint_black && swatch == designcraft_color::swatch::BLACK && tint >= 0.999)
    }

    /// Overprint for what is painted until the matching pop: `/op` for fills, `/OP` for strokes,
    /// and `/OPM 1`, so a CMYK paint's zero components leave the inks beneath it alone. Returns
    /// whether it pushed. PDF/A exports are RGB and leave overprint out.
    pub(crate) fn push_overprint(&mut self, s: &mut Surface, fill: bool, stroke: bool) -> bool {
        if !fill && !stroke {
            return false;
        }
        if self.rgb_only {
            self.warn(if self.srgb { "Output: overprint was left out (sRGB output has no inks)" } else { "PDF/A: overprint was left out" });
            return false;
        }
        s.push_overprint(krilla::blend::Overprint { fill, stroke, nonzero: true });
        true
    }

    pub(crate) fn warn(&mut self, w: impl Into<String>) {
        let w = w.into();
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// A swatch + tint as a PDF colour: spot swatches (and tints of them) become `/Separation`
    /// with the swatch's values as the alternate space; process colours stay in their device space.
    pub(crate) fn swatch_color(&self, name: &str, tint: f32) -> Option<krilla::color::Color> {
        use krilla::color::separation::{Color as SepColor, SeparationColorant, SeparationSpace};
        let mut n = name;
        let mut t = tint;
        for _ in 0..8 {
            let sw = self.doc.swatch(n)?;
            match &sw.value {
                SwatchValue::None => return None,
                // [Paper] prints no ink (it knocks out what lies below); its colour is only what
                // the screen shows. Written as RGB white (`1 1 1 rg`) it would put DeviceRGB in a
                // CMYK print file.
                SwatchValue::Paper { .. } if self.for_print() => {
                    return Some(device(&Color::cmyk(0.0, 0.0, 0.0, 0.0), ColorOut { to_cmyk: None, ..self.color_out() }));
                }
                SwatchValue::Tint { base, tint: bt } => {
                    t *= bt;
                    n = base;
                }
                SwatchValue::Registration => return Some(registration(t, self.color_out())),
                SwatchValue::Color { color: _, color_type: ColorType::Spot } => {
                    // Ink Manager: an alias prints on another ink; converted inks go to process.
                    let (ink, process) = crate::inks::spot_output(self.doc, &self.inks, &sw.name);
                    let target =
                        self.doc.swatch(ink).filter(|w| matches!(w.value, SwatchValue::Color { color_type: ColorType::Spot, .. })).unwrap_or(sw);
                    let SwatchValue::Color { color, .. } = &target.value else { break };
                    // Into sRGB every spot prints as process: the file has no inks.
                    if process || self.srgb {
                        return Some(self.process(&designcraft_color::swatch::apply_tint(*color, t)));
                    }
                    let space = SeparationSpace::new(SeparationColorant::Custom(target.name.clone()), regular(color, self.color_out()));
                    return Some(SepColor::new(q(t), space).into());
                }
                _ => break,
            }
        }
        self.doc.resolve_color(name, tint).map(|c| self.process(&c))
    }

    /// A process colour in its own device space, except RGB in PDF/X-1a with a rendering intent
    /// other than relative colorimetric, or with black point compensation: converted here into
    /// CMYK with them, as the flattener would convert it relative colorimetric without.
    fn process(&self, c: &Color) -> krilla::color::Color {
        if let (Some(conversion), Color::Rgb { r, g, b }) = (&self.x1a_process, *c)
            && let Some([c, m, y, k]) = conversion.cmyk([q(r), q(g), q(b)])
        {
            return device(&Color::cmyk(c, m, y, k), self.color_out());
        }
        device(c, self.color_out())
    }
}

#[cfg(test)]
mod upright_rect_tests {
    use super::*;

    #[test]
    fn only_an_outline_around_its_bounds_is_an_upright_rectangle() {
        let path = |points: &[(f64, f64)], close: bool| {
            let mut bp = BezPath::new();
            bp.move_to(points[0]);
            points[1..].iter().for_each(|p| bp.line_to(*p));
            if close {
                bp.close_path();
            }
            upright_rect(&bp)
        };
        let whole = Some(Rect::new(0.0, 0.0, 100.0, 50.0));
        assert_eq!(path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)], true), whole);
        assert_eq!(path(&[(0.0, 0.0), (0.0, 50.0), (100.0, 50.0), (100.0, 0.0), (0.0, 0.0)], true), whole, "the other way round, closed by a side");
        assert_eq!(path(&[(0.0, 0.0), (100.0, 0.0), (0.0, 0.0), (0.0, 50.0), (0.0, 0.0)], true), None, "there and back twice");
        assert_eq!(path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)], true), None, "a triangle");
        assert_eq!(path(&[(0.0, 0.0), (60.0, 0.0), (60.0, 20.0), (100.0, 20.0), (100.0, 50.0), (0.0, 50.0)], true), None, "a step");
    }
}
