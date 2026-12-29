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
    // Read through the session: other tests' sessions set the process-wide active context too.
    s.set_active(0);
    let tagged = s.execute("color.convert", &cyan).unwrap();
    assert_ne!(tagged, untagged, "the tagged document converts through its own CMYK profile");
    assert_eq!(profiles(&mut s)["cmykEffective"], other_cmyk(), "the tagged document's context applies");
    s.set_active(1);
    assert_eq!(s.execute("color.convert", &cyan).unwrap(), untagged, "switching back restores the working space");
    assert_eq!(profiles(&mut s)["cmykEffective"], cms::working().cmyk, "the working space applies again");
}

#[test]
fn assigning_profiles_writes_a_new_recovery_checkpoint() {
    let _settings = colormgmt::lock_settings();
    let dir = tempfile::tempdir().unwrap();
    let recovery = json!({"dir": dir.path().join("recovery")});
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap();
    s.execute("file.recovery.save", &recovery).unwrap();
    let saved = |s: &mut Session| s.execute("file.recovery.save", &recovery).unwrap()["saved"].clone();
    assert_eq!(saved(&mut s), 0, "the checkpoint is current");
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    assert_eq!(saved(&mut s), 1, "the assigned profile is a new state to keep");
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    assert_eq!(saved(&mut s), 0, "assigning the same profile again changes nothing");
}

/// Book PDF export reads chapters no session shows: their own profile bytes are registered for
/// the export, and a profile none can be found for is a warning.
#[test]
fn book_pdf_export_registers_chapter_profiles_and_warns_about_missing_ones() {
    use designcraft_color::cms::DocProfile;
    use designcraft_doc::Asset;
    let _settings = colormgmt::lock_settings();
    const EMBEDDED: &str = "FND-CMS Test Book Chapter CMYK";
    const ABSENT: &str = "FND-CMS Test Book Absent CMYK";
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook")})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let blank = (*s.doc().unwrap().doc).clone();
    s.execute("file.close", &json!({})).unwrap();
    for (file, name, bytes) in [("a.designcraft", EMBEDDED, Some(cmyk_icc(EMBEDDED))), ("b.designcraft", ABSENT, None)] {
        // Written without a session showing it, which would register its profile.
        let mut doc = blank.clone();
        let asset = bytes.map(|b| {
            let id = AssetId(doc.alloc());
            doc.add_asset(Asset::icc_profile(id, name, b)).0
        });
        doc.color_profiles.cmyk = Some(DocProfile { name: name.into(), asset });
        let path = dir.path().join(file);
        std::fs::write(&path, designcraft_engine::cmd::to_bytes(&doc).unwrap()).unwrap();
        s.execute("book.add", &json!({"path": path})).unwrap();
    }
    assert!(!cms::profiles().iter().any(|p| p.name == EMBEDDED));
    let r = s.execute("book.exportPdf", &json!({})).unwrap();
    assert!(cms::profiles().iter().any(|p| p.name == EMBEDDED), "the chapter's profile is registered");
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains(ABSENT) && !warnings.contains(EMBEDDED), "{r}");
}
