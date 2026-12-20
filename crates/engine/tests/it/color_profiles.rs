//! Document colour profiles (Edit › Assign Profiles): they travel with the file, keep colour
//! numbers unless asked to convert, and the colour context follows the document shown.

use designcraft_color::cms;
use designcraft_color::{Color, SwatchValue};
use designcraft_doc::AssetId;
use designcraft_engine::{DocState, Session, colormgmt};
use serde_json::{Value, json};

/// ICC bytes of a CMYK profile of our own, described as `name`.
fn cmyk_icc(name: &str) -> Vec<u8> {
    let mut profile = cms::icc_out::generic_cmyk_profile().unwrap().clone();
    profile.description = name.into();
    profile.with_encoded_bytes().to_bytes().to_vec()
}

/// A built-in CMYK profile other than the working one.
fn other_cmyk() -> &'static str {
    if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK }
}

fn profiles(s: &mut Session) -> Value {
    s.execute("color.documentProfiles", &json!({})).unwrap()
}

#[test]
fn assigned_profiles_survive_save_and_reopen_and_undo_restores_untagged() {
    let _settings = colormgmt::lock_settings();
    const NAME: &str = "FND-CMS Test Press CMYK";
    cms::register_icc(&cmyk_icc(NAME), Some(NAME.into())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tagged.designcraft");

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let assigned = s.execute("color.assignProfiles", &json!({"cmyk": NAME, "solidIntent": "absolute", "imageIntent": "perceptual"})).unwrap();
    assert_eq!(assigned["cmykEffective"], NAME);
    s.execute("file.saveAs", &json!({"path": path})).unwrap();

    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path": path})).unwrap();
    let back = profiles(&mut reopened);
    for key in ["rgb", "cmyk", "solidIntent", "imageIntent", "blendIntent"] {
        assert_eq!(back[key], assigned[key], "{key}");
    }
    // The saved file keeps the profile's bytes (compacting assets on save left them).
    let doc = reopened.doc().unwrap().doc.clone();
    let asset = doc.color_profiles.cmyk.as_ref().and_then(|t| t.asset).expect("a loaded profile is embedded");
    assert!(doc.assets[&AssetId(asset)].is_icc_profile());

    // A session that never loaded the profile resolves the tag through those bytes.
    const UNLOADED: &str = "FND-CMS Test Unloaded CMYK";
    assert!(!cms::profiles().iter().any(|p| p.name == UNLOADED));
    let mut elsewhere = (*doc).clone();
    elsewhere.color_profiles.cmyk.as_mut().unwrap().name = UNLOADED.into();
    reopened.add_document(DocState::new(elsewhere, None));
    let resolved = profiles(&mut reopened);
    assert_eq!(resolved["cmykEffective"], UNLOADED);
    assert_eq!(resolved["missing"], json!([]));

    s.execute("edit.undo", &json!({})).unwrap();
    let undone = profiles(&mut s);
    assert_eq!((&undone["cmyk"], &undone["solidIntent"]), (&Value::Null, &json!("settings")));
    assert_eq!(undone["cmykEffective"], cms::working().cmyk);
}

/// The value of swatch `name` of the active document.
fn swatch_color(s: &Session, name: &str) -> Color {
    match s.doc().unwrap().doc.swatches.iter().find(|w| w.name == name).map(|w| &w.value) {
        Some(SwatchValue::Color { color, .. }) => *color,
        other => panic!("{name}: {other:?}"),
    }
}

/// `c` as Lab through the active document's colour context.
fn lab(s: &mut Session, c: Color) -> [f64; 3] {
    let l = s.execute("color.convert", &json!({"color": c, "to": "lab"})).unwrap();
    ["l", "a", "b"].map(|k| l[k].as_f64().unwrap())
}

fn delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>().sqrt()
}

#[test]
fn assigning_keeps_numbers_and_converting_keeps_the_look() {
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("swatch.create", &json!({"name": "Press", "color": {"c": 60, "m": 10, "y": 0, "k": 0}})).unwrap();
    let numbers = swatch_color(&s, "Press");
    let look = lab(&mut s, numbers);

    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    assert_eq!(swatch_color(&s, "Press"), numbers, "assigning keeps the numbers");
    let assigned = delta_e(lab(&mut s, numbers), look);
    assert!(assigned > 1.0, "the same numbers look different in the assigned profile: ΔE {assigned}");

    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk(), "convert": true})).unwrap();
    let converted = swatch_color(&s, "Press");
    assert_ne!(converted, numbers, "converting changes the numbers");
    let kept = delta_e(lab(&mut s, converted), look);
    assert!(kept < assigned && kept < 5.0, "converted numbers keep the look: ΔE {kept}, unconverted {assigned}");
}

#[test]
fn the_colour_context_follows_the_document_shown() {
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let cyan = json!({"color": {"model": "cmyk", "c": 0.6, "m": 0.1, "y": 0.0, "k": 0.0}, "to": "rgb"});
    let untagged = s.execute("color.convert", &cyan).unwrap();
    let working = cms::active_settings().cmyk;
    s.set_active(0);
    let tagged = s.execute("color.convert", &cyan).unwrap();
    assert_ne!(tagged, untagged, "the tagged document converts through its own CMYK profile");
    assert_eq!(cms::active_settings().cmyk, other_cmyk(), "the active colour context is the tagged document's");
    s.set_active(1);
    assert_eq!(s.execute("color.convert", &cyan).unwrap(), untagged, "switching back restores the working space");
    assert_eq!(cms::active_settings().cmyk, working, "the active colour context is the working space again");
}
