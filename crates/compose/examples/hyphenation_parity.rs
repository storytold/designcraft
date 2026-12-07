//! Compare the current composer against craft-proof before changing providers.
//!
//! This is a diagnostic, not a claim that the two engines already agree.
//! Run `cargo run --locked -p designcraft-compose --example hyphenation_parity`
//! with and without `CRAFT_I18N_DIR` pointing to the pinned craft-i18n checkout.
//! To exercise the shared runtime loader, append `-- /path/to/language-packs`.
//! This only registers packs for the diagnostic's craft-proof calls, not in the app.
//! Results are character offsets. Matching samples do not establish language parity.

use craft_proof::hyphen::{self as shared, ProofLang};
use designcraft_compose::hyphen::{self as local, Lang};

fn main() {
    let pack_dir = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if let Some(dir) = pack_dir {
        craft_proof::packs::set_packs_dir(Some(dir));
        let installed = craft_proof::packs::installed();
        let errors = craft_proof::packs::load_errors();
        assert!(!installed.is_empty(), "no installed packs: {errors:?}");
        assert!(errors.is_empty(), "could not load packs: {errors:?}");
        let locales: Vec<_> = installed.into_iter().map(|pack| pack.locale).collect();
        println!("Installed proof pack locales: {locales:?}");
    }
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
