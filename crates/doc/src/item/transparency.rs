//! Transparency per level: the opacity, blend mode and effects of an object's fill, stroke, text
//! and placed graphic, beside the object level kept in `Item::opacity`, `blend` and `effects`.

use designcraft_color::BlendMode;
use serde::{Deserialize, Serialize};

use super::Effects;

/// One level's opacity (0–1), blend mode and effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Transparency {
    pub opacity: f32,
    pub blend: BlendMode,
    pub effects: Effects,
}

impl Default for Transparency {
    fn default() -> Self {
        Transparency { opacity: 1.0, blend: BlendMode::Normal, effects: Effects::default() }
    }
}

impl Transparency {
    pub fn is_default(&self) -> bool {
        *self == Transparency::default()
    }

    /// Does this level draw differently from Normal 100 % with no effects?
    pub fn any(&self) -> bool {
        self.opacity < 1.0 || self.blend != BlendMode::Normal || self.effects.any()
    }

    /// This level with its opacity in 0–1 and its effects sanitized, or an error naming the first
    /// value that isn't a finite number.
    pub fn sanitized(mut self) -> Result<Transparency, String> {
        if !self.opacity.is_finite() {
            return Err("opacity must be a finite number".into());
        }
        self.opacity = self.opacity.clamp(0.0, 1.0);
        self.effects = self.effects.sanitized()?;
        Ok(self)
    }
}

/// The fill, stroke and text levels of an item. The object level stays on the item itself and the
/// graphic level on its [`super::Graphic`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Levels {
    #[serde(skip_serializing_if = "Transparency::is_default")]
    pub fill: Transparency,
    #[serde(skip_serializing_if = "Transparency::is_default")]
    pub stroke: Transparency,
    #[serde(skip_serializing_if = "Transparency::is_default")]
    pub text: Transparency,
}

impl Levels {
    pub fn is_default(&self) -> bool {
        self.fill.is_default() && self.stroke.is_default() && self.text.is_default()
    }

    pub fn any(&self) -> bool {
        self.fill.any() || self.stroke.any() || self.text.any()
    }
}

/// A part of an object that takes its own transparency (Effects panel rows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Object,
    Fill,
    Stroke,
    Text,
    Graphic,
}

impl Level {
    pub const ALL: [Level; 5] = [Level::Object, Level::Stroke, Level::Fill, Level::Text, Level::Graphic];

    /// The level named by its lowercase id (`fill`) or its English label (`Fill`).
    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| s == l.id() || s == l.label())
    }

    /// The lowercase id used in command params and results.
    pub fn id(self) -> &'static str {
        match self {
            Level::Object => "object",
            Level::Fill => "fill",
            Level::Stroke => "stroke",
            Level::Text => "text",
            Level::Graphic => "graphic",
        }
    }

    /// The English label (a group's object level is shown as "Group" by the UI).
    pub fn label(self) -> &'static str {
        match self {
            Level::Object => "Object",
            Level::Fill => "Fill",
            Level::Stroke => "Stroke",
            Level::Text => "Text",
            Level::Graphic => "Graphic",
        }
    }
}
