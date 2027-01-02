//! Document swatches with InDesign semantics: named swatches that page items reference by name,
//! the four special swatches (`[None]`, `[Paper]`, `[Black]`, `[Registration]`), process vs spot
//! colours, tints of a base swatch and gradient swatches. The default set's composition is ours;
//! the CMYK naming convention (`C=100 M=0 Y=0 K=0`) is a plain description of the ink values.

use serde::{Deserialize, Serialize};

use crate::{Color, Gradient};

pub const NONE: &str = "[None]";
pub const PAPER: &str = "[Paper]";
pub const BLACK: &str = "[Black]";
pub const REGISTRATION: &str = "[Registration]";

/// Process colours print as CMYK separations; spot colours on their own plate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorType {
    #[default]
    Process,
    Spot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SwatchValue {
    None,
    Paper {
        color: Color,
    },
    Registration,
    Color {
        color: Color,
        color_type: ColorType,
    },
    /// A tint (0..=1) of another colour swatch.
    Tint {
        base: String,
        tint: f32,
    },
    Gradient {
        gradient: Gradient,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    pub name: String,
    pub value: SwatchValue,
    /// Special swatches can't be deleted or renamed.
    #[serde(default)]
    pub locked: bool,
    /// User-named (false = the name is derived from the colour values and tracks edits).
    #[serde(default)]
    pub named: bool,
    /// An unnamed colour (mixed in the Color panel or picker): applied to objects but not
    /// listed in the Swatches panel until Add to Swatches.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl Swatch {
    pub fn color(name: &str, c: Color) -> Self {
        Swatch {
            name: name.into(),
            value: SwatchValue::Color { color: c, color_type: ColorType::Process },
            locked: false,
            named: true,
            hidden: false,
        }
    }
    pub fn cmyk(c: f32, m: f32, y: f32, k: f32) -> Self {
        let col = Color::cmyk(c, m, y, k);
        Swatch {
            name: cmyk_name(c, m, y, k),
            value: SwatchValue::Color { color: col, color_type: ColorType::Process },
            locked: false,
            named: false,
            hidden: false,
        }
    }
    pub fn is_special(&self) -> bool {
        matches!(self.value, SwatchValue::None | SwatchValue::Paper { .. } | SwatchValue::Registration) || self.name == BLACK
    }
}

/// `C=100 M=0 Y=0 K=0`.
pub fn cmyk_name(c: f32, m: f32, y: f32, k: f32) -> String {
    let p = |v: f32| (v * 100.0).round() as i32;
    format!("C={} M={} Y={} K={}", p(c), p(m), p(y), p(k))
}

/// The name Name with Color Value gives a colour: `C=100 M=0 Y=0 K=0`, or `R=16 G=128 B=128`.
pub fn value_name(c: Color) -> String {
    match c {
        Color::Cmyk { c, m, y, k } => cmyk_name(c, m, y, k),
        other => {
            let [r, g, b] = other.to_rgb();
            // `+ 0.0` turns -0.0 into 0.0 so it prints as "0", not "-0".
            let p = |v: f32| (v * 255.0).round() + 0.0;
            format!("R={} G={} B={}", p(r), p(g), p(b))
        }
    }
}

/// Resolve a swatch name + tint into a display colour. `None` for `[None]` or unknown names.
/// Gradients resolve to their first stop (callers that render gradients use [`resolve_gradient`]).
pub fn resolve(swatches: &[Swatch], name: &str, tint: f32) -> Option<Color> {
    resolve_depth(&|n| swatches.iter().find(|s| s.name == n), name, tint, 0)
}

fn resolve_depth<'a>(find: &dyn Fn(&str) -> Option<&'a Swatch>, name: &str, tint: f32, depth: u8) -> Option<Color> {
    if depth > 8 {
        return None;
    }
    let s = find(name)?;
    let base = match &s.value {
        SwatchValue::None => return None,
        SwatchValue::Paper { color } => return Some(*color),
        SwatchValue::Registration => Color::cmyk(1.0, 1.0, 1.0, 1.0),
        SwatchValue::Color { color, .. } => *color,
        SwatchValue::Tint { base, tint: t } => return resolve_depth(find, base, t * tint, depth + 1),
        SwatchValue::Gradient { gradient } => gradient.stops.first().map(|s| s.color)?,
    };
    Some(apply_tint(base, tint))
}

/// Swatches by name, built once, for a caller that resolves many names against one list (a panel
/// listing every swatch): each lookup is a hash probe instead of a search of the whole list. The
/// first swatch of a name wins, as in [`resolve`].
pub struct SwatchIndex<'a> {
    by_name: std::collections::HashMap<&'a str, &'a Swatch>,
}

impl<'a> SwatchIndex<'a> {
    pub fn new(swatches: &'a [Swatch]) -> Self {
        let mut by_name = std::collections::HashMap::with_capacity(swatches.len());
        for s in swatches {
            by_name.entry(s.name.as_str()).or_insert(s);
        }
        SwatchIndex { by_name }
    }

    /// [`resolve`] through the index.
    pub fn resolve(&self, name: &str, tint: f32) -> Option<Color> {
        resolve_depth(&|n| self.by_name.get(n).copied(), name, tint, 0)
    }

    /// [`resolve_gradient`] through the index.
    pub fn gradient(&self, name: &str) -> Option<&'a Gradient> {
        match &self.by_name.get(name)?.value {
            SwatchValue::Gradient { gradient } => Some(gradient),
            _ => None,
        }
    }
}

pub fn resolve_gradient<'a>(swatches: &'a [Swatch], name: &str) -> Option<&'a Gradient> {
    match &swatches.iter().find(|s| s.name == name)?.value {
        SwatchValue::Gradient { gradient } => Some(gradient),
        _ => None,
    }
}

/// Tint = ink percentage: CMYK/Gray components scale; RGB mixes towards white.
pub fn apply_tint(c: Color, tint: f32) -> Color {
    let t = tint.clamp(0.0, 1.0);
    if (t - 1.0).abs() < f32::EPSILON {
        return c;
    }
    match c {
        Color::Cmyk { c, m, y, k } => Color::cmyk(c * t, m * t, y * t, k * t),
        Color::Gray { k } => Color::gray(k * t),
        Color::Rgb { r, g, b } => Color::rgb(1.0 - (1.0 - r) * t, 1.0 - (1.0 - g) * t, 1.0 - (1.0 - b) * t),
    }
}

/// A new document's swatches, in panel order: InDesign's four specials, then its six process
/// colours (cyan, magenta, yellow, red, green and blue as C=15 M=100 Y=100, C=75 M=5 Y=100 and
/// C=100 M=90 Y=10).
pub fn default_swatches() -> Vec<Swatch> {
    let special = |name: &str, value: SwatchValue| Swatch { name: name.into(), value, locked: true, named: true, hidden: false };
    let mut v = vec![
        special(NONE, SwatchValue::None),
        special(REGISTRATION, SwatchValue::Registration),
        special(PAPER, SwatchValue::Paper { color: Color::WHITE }),
        special(BLACK, SwatchValue::Color { color: Color::cmyk(0.0, 0.0, 0.0, 1.0), color_type: ColorType::Process }),
    ];
    for (c, m, y, k) in
        [(1.0, 0.0, 0.0, 0.0), (0.0, 1.0, 0.0, 0.0), (0.0, 0.0, 1.0, 0.0), (0.15, 1.0, 1.0, 0.0), (0.75, 0.05, 1.0, 0.0), (1.0, 0.9, 0.1, 0.0)]
    {
        v.push(Swatch::cmyk(c, m, y, k));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_resolves_as_the_list_does_first_swatch_of_a_name_winning() {
        let mut list = default_swatches();
        list.push(Swatch::color("Brand", Color::rgb(1.0, 0.0, 0.0)));
        list.push(Swatch::color("Brand", Color::rgb(0.0, 1.0, 0.0)));
        list.push(Swatch {
            name: "Brand 50".into(),
            value: SwatchValue::Tint { base: "Brand".into(), tint: 0.5 },
            locked: false,
            named: true,
            hidden: false,
        });
        let gradient = Gradient::default();
        list.push(Swatch {
            name: "Fade".into(),
            value: SwatchValue::Gradient { gradient: gradient.clone() },
            locked: false,
            named: true,
            hidden: false,
        });
        let index = SwatchIndex::new(&list);
        assert_eq!(index.gradient("Fade"), Some(&gradient));
        for s in &list {
            assert_eq!(index.resolve(&s.name, 0.8), resolve(&list, &s.name, 0.8), "{}", s.name);
            assert_eq!(index.gradient(&s.name), resolve_gradient(&list, &s.name));
        }
        assert_eq!(index.resolve("Missing", 1.0), None);
    }

    #[test]
    fn value_name_has_no_negative_zero() {
        assert_eq!(value_name(Color::rgb(-0.001, 0.5, 1.0)), "R=0 G=128 B=255");
    }

    #[test]
    fn defaults_start_with_specials() {
        let s = default_swatches();
        assert_eq!(s[0].name, NONE);
        assert_eq!(s[3].name, BLACK);
        assert!(s[..4].iter().all(|s| s.locked));
        assert!(s.iter().any(|s| s.name == "C=100 M=0 Y=0 K=0"));
    }

    /// The Swatches panel of a new InDesign document (Zero2Graphic's page layout tutorial, 3:22).
    #[test]
    fn defaults_are_indesigns_ten() {
        let names: Vec<String> = default_swatches().into_iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "[None]",
                "[Registration]",
                "[Paper]",
                "[Black]",
                "C=100 M=0 Y=0 K=0",
                "C=0 M=100 Y=0 K=0",
                "C=0 M=0 Y=100 K=0",
                "C=15 M=100 Y=100 K=0",
                "C=75 M=5 Y=100 K=0",
                "C=100 M=90 Y=10 K=0",
            ]
        );
    }

    #[test]
    fn resolves_tints_and_specials() {
        let mut s = default_swatches();
        s.push(Swatch {
            name: "Half cyan".into(),
            value: SwatchValue::Tint { base: "C=100 M=0 Y=0 K=0".into(), tint: 0.5 },
            locked: false,
            named: true,
            hidden: false,
        });
        assert_eq!(resolve(&s, NONE, 1.0), None);
        assert_eq!(resolve(&s, PAPER, 1.0), Some(Color::WHITE));
        assert_eq!(resolve(&s, BLACK, 0.4), Some(Color::cmyk(0.0, 0.0, 0.0, 0.4)));
        assert_eq!(resolve(&s, "Half cyan", 0.5), Some(Color::cmyk(0.25, 0.0, 0.0, 0.0)));
        assert_eq!(resolve(&s, "missing", 1.0), None);
    }

    #[test]
    fn tint_cycles_terminate() {
        let s = vec![
            Swatch { name: "a".into(), value: SwatchValue::Tint { base: "b".into(), tint: 0.5 }, locked: false, named: true, hidden: false },
            Swatch { name: "b".into(), value: SwatchValue::Tint { base: "a".into(), tint: 0.5 }, locked: false, named: true, hidden: false },
        ];
        assert_eq!(resolve(&s, "a", 1.0), None);
    }

    #[test]
    fn rgb_tint_mixes_to_white() {
        let c = apply_tint(Color::rgb(1.0, 0.0, 0.0), 0.5);
        assert_eq!(c, Color::rgb(1.0, 0.5, 0.5));
    }
}
