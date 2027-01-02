//! The swatches pasted colours and gradients use: an existing swatch of the same definition, else
//! a new unnamed one, hidden from the Swatches panel until Add to Swatches, as InDesign makes for
//! pasted colours. SVG paste and craft-objects paste share these.

use std::collections::{HashMap, HashSet};

use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_color::{Color, ColorType, Gradient};
use designcraft_doc::Document;

/// A colour as a key: equal colours, equal keys (`+ 0.0` makes -0 and 0 one key).
type ColorKey = (u8, [u32; 4]);

fn key(c: Color) -> ColorKey {
    let b = |v: f32| (v + 0.0).to_bits();
    match c {
        Color::Rgb { r, g, b: bl } => (0, [b(r), b(g), b(bl), 0]),
        Color::Cmyk { c, m, y, k } => (1, [b(c), b(m), b(y), b(k)]),
        Color::Gray { k } => (2, [b(k), 0, 0, 0]),
    }
}

/// The document's process colour and gradient swatches by definition, and its swatch names,
/// looked up once per paste (a paste can hold tens of thousands of colours).
pub(crate) struct PasteSwatches {
    by_color: HashMap<ColorKey, String>,
    names: HashSet<String>,
    /// Gradient swatches by definition (existing ones and those this paste made).
    gradients: Vec<(Gradient, String)>,
    /// The number to try next after "Gradient": every name below it is taken.
    gradient_next: usize,
}

impl PasteSwatches {
    pub(crate) fn new(d: &Document) -> Self {
        let mut by_color = HashMap::new();
        let mut gradients = Vec::new();
        for w in &d.swatches {
            match &w.value {
                // The first swatch of a colour is the one, as a search from the start finds it.
                SwatchValue::Color { color, color_type: ColorType::Process } => {
                    by_color.entry(key(*color)).or_insert_with(|| w.name.clone());
                }
                SwatchValue::Gradient { gradient } => gradients.push((gradient.clone(), w.name.clone())),
                _ => {}
            }
        }
        Self { by_color, names: d.swatches.iter().map(|w| w.name.clone()).collect(), gradients, gradient_next: 1 }
    }

    fn push_hidden(&mut self, d: &mut Document, base: &str, value: SwatchValue) -> String {
        let name = designcraft_doc::Styles::unique_name(|n| self.names.contains(n), base);
        self.names.insert(name.clone());
        d.swatches.push(Swatch { name: name.clone(), value, locked: false, named: false, hidden: true });
        name
    }

    /// The process swatch holding exactly `color`: an existing one, else a new unnamed one named
    /// by its values.
    pub(crate) fn color(&mut self, d: &mut Document, color: Color) -> String {
        let k = key(color);
        if let Some(name) = self.by_color.get(&k) {
            return name.clone();
        }
        let base = match color {
            // From the components themselves: `value_name` goes through the working RGB space.
            Color::Rgb { r, g, b } => {
                let p = |v: f32| (v * 255.0).round() + 0.0;
                format!("R={} G={} B={}", p(r), p(g), p(b))
            }
            other => designcraft_color::swatch::value_name(other),
        };
        let name = self.push_hidden(d, &base, SwatchValue::Color { color, color_type: ColorType::Process });
        self.by_color.insert(k, name.clone());
        name
    }

    /// A free "Gradient" name. The search resumes where the last one was given out, so a paste of
    /// many gradients doesn't rescan them all for each one.
    fn gradient_name(&mut self) -> String {
        let first = self.gradient_next.max(1);
        // Of any `names.len() + 1` names, at most `names.len()` are taken: one in this range is free.
        for i in first..=first.saturating_add(self.names.len()) {
            let name = if i == 1 { "Gradient".to_string() } else { format!("Gradient {i}") };
            if !self.names.contains(&name) {
                self.gradient_next = i.saturating_add(1);
                return name;
            }
        }
        "Gradient".to_string()
    }

    /// The gradient swatch holding `gradient`: an existing one, else a new unnamed one.
    pub(crate) fn gradient(&mut self, d: &mut Document, gradient: &Gradient) -> String {
        if let Some((_, name)) = self.gradients.iter().find(|(g, _)| g == gradient) {
            return name.clone();
        }
        let base = self.gradient_name();
        let name = self.push_hidden(d, &base, SwatchValue::Gradient { gradient: gradient.clone() });
        self.gradients.push((gradient.clone(), name.clone()));
        name
    }

    /// The swatch named `name`: the document's own when it has one (its definition wins, as
    /// Paste adopts only the swatches a document lacks), else a new named swatch of `value`.
    pub(crate) fn named(&mut self, d: &mut Document, name: &str, value: SwatchValue) -> String {
        if self.names.insert(name.to_string()) {
            if let SwatchValue::Gradient { gradient } = &value {
                self.gradients.push((gradient.clone(), name.to_string()));
            }
            d.swatches.push(Swatch { name: name.to_string(), value, locked: false, named: true, hidden: false });
        }
        name.to_string()
    }
}
