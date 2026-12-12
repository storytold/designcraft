//! Compare the current composer against craft-proof before changing providers.
//!
//! This is a diagnostic, not a claim that the two engines already agree.
//! Run `cargo run --locked -p designcraft-compose --example hyphenation_parity`
//! with and without `CRAFT_I18N_DIR` pointing to the pinned craft-i18n checkout.
//! To exercise the shared runtime loader, append `-- /path/to/language-packs`.
//! This only registers packs for the diagnostic's craft-proof calls, not in the app.
//! Results are character offsets. Matching samples do not establish language parity.
//!
//! Each line also gives where the breaks came from on each side. A shared `None` means
//! craft-proof had no data for the word (nothing embedded, no pack); `Rules` means its
//! rule-based hyphenation, which the local hyphenation does not have. The unelided Italian and
//! French controls tell missing patterns apart from the elision handling: if a control matches
//! and its elided form differs, the difference is in how the apostrophe is handled.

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
    println!("Embedded proof data locales: {:?}", craft_proof::packs::embedded_locales());
    let samples = [
        ("en-US", "English", "hyphenation"),
        ("en-US", "English", "typography"),
        ("de-DE", "German: 2006 Reform", "Silbentrennung"),
        // Controls without an elision, then the elided forms.
        ("fr-FR", "French", "automobile"),
        ("fr-FR", "French", "imprimerie"),
        ("fr-FR", "French", "l'automobile"),
        ("fr-FR", "French", "l'imprimerie"),
        // One letter of the word after the elision before the first break: the local limits
        // count only the word after the apostrophe.
        ("fr-FR", "French", "l'avion"),
        ("it-IT", "Italian", "automobile"),
        ("it-IT", "Italian", "impaginazione"),
        ("it-IT", "Italian", "dell'automobile"),
        ("it-IT", "Italian", "dell'impaginazione"),
        ("it-IT", "Italian", "l'amore"),
        ("hi-IN", "Hindi", "विद्यार्थी"),
        ("mr-IN", "Marathi", "महाराष्ट्र"),
        ("bn-IN", "Bengali", "বিশ্ববিদ্যালয়"),
        ("as-IN", "Assamese", "বিশ্ববিদ্যালয়"),
        ("gu-IN", "Gujarati", "વિશ્વવિદ્યાલય"),
        // Tippi (ੰ): the akshara rules break after it, the hyph-pa patterns don't. Control without it.
        ("pa-IN", "Punjabi", "ਪੰਜਾਬੀ"),
        ("pa-IN", "Punjabi", "ਸੰਗੀਤ"),
        ("pa-IN", "Punjabi", "ਗੁਰਮੁਖੀ"),
        ("or-IN", "Odia", "ଓଡ଼ିଶା"),
        ("ta-IN", "Tamil", "தொழில்நுட்பம்"),
        ("te-IN", "Telugu", "విశ్వవిద్యాలయం"),
        ("kn-IN", "Kannada", "ವಿಶ್ವವಿದ್ಯಾಲಯ"),
        ("ml-IN", "Malayalam", "തിരുവനന്തപുരം"),
    ];
    let local_limits = local::Limits::default();
    let shared_limits = shared::Limits::default();
    for (tag, language, word) in samples {
        match Lang::for_language(language) {
            Some(lang) => {
                let proof = ProofLang::from_tag(Some(tag));
                let old = local::hyphen_points_in(word, &local_limits, lang);
                let new = shared::hyphen_points_in(word, &shared_limits, proof);
                let (_, old_source) = local::word_breaks_in(word, lang);
                let (_, new_source) = shared::word_breaks_in(word, proof);
                println!(
                    "{tag} {word:?}: local={old:?} ({old_source:?}) shared={new:?} ({new_source:?}) {}",
                    if old == new { "same" } else { "DIFFERENT" }
                );
            }
            None => println!("{tag} {word:?}: local language not available"),
        }
    }
}
