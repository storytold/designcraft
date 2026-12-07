//! Compare the current composer against craft-proof before changing providers.
//!
//! This is a diagnostic, not a claim that the two engines already agree.
//! Run with and without CRAFT_I18N_DIR to compare build-time embedding.
//! Each changed result is printed in character offsets so it can be reviewed.

use craft_proof::hyphen::{self as shared, ProofLang};
use designcraft_compose::hyphen::{self as local, Lang};

fn main() {
    let samples = [
        ("en-US", "English", "hyphenation"),
        ("en-US", "English", "typography"),
        ("de-DE", "German: 2006 Reform", "Silbentrennung"),
        ("fr-FR", "French", "l'automobile"),
        ("it-IT", "Italian", "dell'automobile"),
        ("hi-IN", "Hindi", "αñ╡αñ┐αñªαÑìαñ»αñ╛αñ░αÑìαñÑαÑÇ"),
        ("mr-IN", "Marathi", "αñ«αñ╣αñ╛αñ░αñ╛αñ╖αÑìαñƒαÑìαñ░"),
        ("bn-IN", "Bengali", "αª¼αª┐αª╢αºìαª¼αª¼αª┐αªªαºìαª»αª╛αª▓αª»αª╝"),
        ("as-IN", "Assamese", "αª¼αª┐αª╢αºìαª¼αª¼αª┐αªªαºìαª»αª╛αª▓αª»αª╝"),
        ("gu-IN", "Gujarati", "α¬╡α¬┐α¬╢α½ìα¬╡α¬╡α¬┐α¬ªα½ìα¬»α¬╛α¬▓α¬»"),
        ("pa-IN", "Punjabi", "α¿¬α⌐░α¿£α¿╛α¿¼α⌐Ç"),
        ("or-IN", "Odia", "α¼ôα¼íα¼╝α¼┐α¼╢α¼╛"),
        ("ta-IN", "Tamil", "α«ñα»èα«┤α«┐α«▓α»ìα«¿α»üα«ƒα»ìα«¬α««α»ì"),
        ("te-IN", "Telugu", "α░╡α░┐α░╢α▒ìα░╡α░╡α░┐α░ªα▒ìα░»α░╛α░▓α░»α░é"),
        ("kn-IN", "Kannada", "α▓╡α▓┐α▓╢α│ìα▓╡α▓╡α▓┐α▓ªα│ìα▓»α▓╛α▓▓α▓»"),
        ("ml-IN", "Malayalam", "α┤ñα┤┐α┤░α╡üα┤╡α┤¿α┤¿α╡ìα┤ñα┤¬α╡üα┤░α┤é"),
    ];
    let local_limits = local::Limits::default();
    let shared_limits = shared::Limits::default();
    for (tag, language, word) in samples {
        match Lang::for_language(language) {
            Some(lang) => {
                let old = local::hyphen_points_in(word, &local_limits, lang);
                let new = shared::hyphen_points_in(word, &shared_limits, ProofLang::from_tag(Some(tag)));
                println!("{tag} {word:?}: local={old:?} shared={new:?} {}", if old == new { "same" } else { "DIFFERENT" });
            }
            None => println!("{tag} {word:?}: local language not available"),
        }
    }
}
