//! Color Settings presets (kind `colorSettings`): the working spaces, policies, Ask toggles,
//! intent and black-point compensation of Edit › Color Settings, kept by name. They don't travel
//! in documents: the settings are process-wide.

use designcraft_color::cms::{ADOBE_RGB, COATED_FOGRA39, ColorSettings, Policy, SRGB};

use super::PresetKind;

impl PresetKind for ColorSettings {
    const ID: &'static str = "colorSettings";
    const LABEL: &'static str = "Color Settings Presets";
    const MAX_USER: usize = 100;

    fn builtins() -> Vec<(String, Self)> {
        let general = ColorSettings::default();
        let prepress = ColorSettings {
            rgb: ADOBE_RGB.into(),
            cmyk: COATED_FOGRA39.into(),
            rgb_policy: Policy::PreserveEmbedded,
            cmyk_policy: Policy::PreserveEmbedded,
            ask_open_mismatch: true,
            ask_paste_mismatch: true,
            ask_open_missing: true,
            ..general.clone()
        };
        let screen = ColorSettings {
            rgb: SRGB.into(),
            cmyk: COATED_FOGRA39.into(),
            rgb_policy: Policy::Convert,
            cmyk_policy: Policy::PreserveEmbedded,
            ..general.clone()
        };
        let off = ColorSettings { enabled: false, ..general.clone() };
        vec![
            ("General Purpose".to_owned(), general),
            ("Prepress".to_owned(), prepress),
            ("Screen".to_owned(), screen),
            ("Off".to_owned(), off),
        ]
    }

    /// The document intents (`image_intent`, `blend_intent`) belong to a document's context, not
    /// to the working settings: a preset never keeps them.
    fn check(&mut self) -> std::result::Result<(), String> {
        self.image_intent = None;
        self.blend_intent = None;
        if self.rgb.trim().is_empty() || self.cmyk.trim().is_empty() {
            return Err("a working space is missing".into());
        }
        if self.rgb_policy == Policy::PreserveNumbers {
            return Err("Preserve Numbers applies to CMYK only".into());
        }
        Ok(())
    }

    fn summary(&self) -> Vec<(&'static str, String)> {
        let yes_no = |b: bool| if b { "Yes" } else { "No" }.to_owned();
        vec![
            ("Color Management", if self.enabled { "On" } else { "Off" }.to_owned()),
            ("RGB Working Space", self.rgb.clone()),
            ("CMYK Working Space", self.cmyk.clone()),
            ("RGB Policy", self.rgb_policy.label().to_owned()),
            ("CMYK Policy", self.cmyk_policy.label().to_owned()),
            ("Ask When Opening (Mismatch)", yes_no(self.ask_open_mismatch)),
            ("Ask When Pasting", yes_no(self.ask_paste_mismatch)),
            ("Ask When Opening (Missing)", yes_no(self.ask_open_missing)),
            ("Intent", self.intent.label().to_owned()),
            ("Black Point Compensation", yes_no(self.bpc)),
        ]
    }
}
