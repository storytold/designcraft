use designcraft_color::Color;
use designcraft_color::cms::{self, Cms, ColorSettings, DocProfile, DocProfiles, Intent};

fn tagged(cmyk: &str) -> DocProfiles {
    DocProfiles { cmyk: Some(DocProfile { name: cmyk.into(), asset: None }), ..Default::default() }
}

/// Resolution order: colour management off ignores every tag; otherwise a tag that resolves wins
/// over the working space, and one that doesn't falls back to it and is reported.
#[test]
fn document_settings_resolve_tags_in_order() {
    let working = ColorSettings::default();
    let (s, missing) = working.for_document(&tagged(cms::GENERIC_CMYK));
    assert_eq!(s.cmyk, cms::GENERIC_CMYK);
    assert!(missing.is_empty(), "{missing:?}");

    let (s, missing) = working.for_document(&tagged("Ghost CMYK"));
    assert_eq!(s.cmyk, working.cmyk);
    assert_eq!(missing, ["Ghost CMYK"]);

    let off = ColorSettings { enabled: false, ..working.clone() };
    for tag in [cms::GENERIC_CMYK, "Ghost CMYK"] {
        let (s, missing) = off.for_document(&tagged(tag));
        assert_eq!(s.cmyk, cms::DEVICE_CMYK, "{tag}");
        assert!(missing.is_empty(), "{tag}: {missing:?}");
    }
}

/// Converting a mid-tone between two CMYK spaces gives new numbers that keep its look better than
/// the old numbers would; between equal spaces the colour is untouched.
#[test]
fn converting_cmyk_changes_numbers_only_between_different_spaces() {
    let settings = ColorSettings { bpc: false, ..Default::default() };
    let fogra = Cms::new(&settings).unwrap();
    let generic = Cms::new(&ColorSettings { cmyk: cms::GENERIC_CMYK.into(), ..settings.clone() }).unwrap();
    let mid = Color::Cmyk { c: 0.4, m: 0.3, y: 0.2, k: 0.1 };

    let converted = generic.convert_from(&fogra, &mid, Intent::RelativeColorimetric);
    assert!(matches!(converted, Color::Cmyk { .. }), "{converted:?}");
    assert_ne!(converted, mid);
    let look = fogra.lab(&mid);
    let kept = cms::delta_e2000(look, generic.lab(&converted));
    let unconverted = cms::delta_e2000(look, generic.lab(&mid));
    assert!(kept < unconverted, "converted ΔE {kept}, unconverted ΔE {unconverted}");

    let same = Cms::new(&settings).unwrap();
    assert_eq!(fogra.convert_from(&same, &mid, Intent::Perceptual), mid);
}
