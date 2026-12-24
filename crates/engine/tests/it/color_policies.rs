//! Colour management policies on open and paste: what happens to a document's or a copy's
//! colour profile that differs from the working space, and the questions asked instead.

use std::path::Path;

use designcraft_color::cms::{self, DocProfile};
use designcraft_color::{Color, SwatchValue};
use designcraft_doc::{Asset, AssetId, Document, ItemId};
use designcraft_engine::{Session, colormgmt};
use serde_json::{Value, json};

/// A built-in CMYK profile other than the working one.
fn other_cmyk() -> &'static str {
    if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK }
}

/// The colour of swatch `name` in the active document; `None` when there is no such colour swatch.
fn swatch_color(s: &Session, name: &str) -> Option<Color> {
    match s.doc().unwrap().doc.swatches.iter().find(|w| w.name == name).map(|w| &w.value) {
        Some(SwatchValue::Color { color, .. }) => Some(*color),
        _ => None,
    }
}

/// The name of the swatch filling object `id` of the active document.
fn fill_of(s: &Session, id: u64) -> String {
    s.doc().unwrap().doc.item(ItemId(id)).unwrap().fill.swatch.clone()
}

/// Save a document tagged with another CMYK profile than the working one to `path`, holding a
/// process swatch "Press", a spot swatch "Spot" and an unnamed colour filling a frame → the
/// frame's id and the unnamed colour's name.
fn save_tagged(path: &Path) -> (u64, String) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("swatch.create", &json!({"name": "Press", "color": {"c": 60, "m": 10, "y": 0, "k": 0}})).unwrap();
    s.execute("swatch.create", &json!({"name": "Spot", "color": {"c": 0, "m": 80, "y": 20, "k": 0}, "spot": true})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
    let unnamed = s.execute("object.color", &json!({"color": {"c": 20, "m": 40, "y": 60, "k": 10}, "ids": [frame]})).unwrap()["swatch"]
        .as_str()
        .unwrap()
        .to_string();
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    (frame, unnamed)
}

#[test]
fn open_policies_convert_keep_or_drop_a_mismatched_profile_and_asking_changes_nothing() {
    let _settings = colormgmt::lock_settings();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("press.designcraft");
    let (frame, unnamed) = save_tagged(&path);
    let open = |settings: Value, params: Value| {
        let mut s = Session::new();
        s.execute("color.settings", &settings).unwrap();
        let mut p = params;
        p["path"] = json!(path);
        let r = s.execute("file.open", &p).unwrap();
        (s, r)
    };
    let (stored, _) = open(json!({"cmykPolicy": "preserve"}), json!({}));
    let (press, spot, plain) =
        (swatch_color(&stored, "Press").unwrap(), swatch_color(&stored, "Spot").unwrap(), swatch_color(&stored, &unnamed).unwrap());
    let tag = |s: &Session| s.doc().unwrap().doc.color_profiles.cmyk.as_ref().map(|t| t.name.clone());

    let (s, r) = open(json!({"cmykPolicy": "convert"}), json!({}));
    assert_eq!(r["colorProfiles"]["cmyk"]["action"], "converted", "{r}");
    assert_eq!(tag(&s), Some(cms::working().cmyk), "tagged with the working space");
    assert_ne!(swatch_color(&s, "Press"), Some(press), "process colours are converted");
    assert_eq!(swatch_color(&s, "Spot"), Some(spot), "spot colours keep their numbers");
    let renamed = fill_of(&s, frame);
    assert_ne!(renamed, unnamed, "the unnamed colour takes its new value's name and its user follows");
    assert!(swatch_color(&s, &renamed).is_some_and(|c| c != plain), "{renamed}");
    assert!(r["warnings"].to_string().contains("converted"), "the conversion is reported: {r}");
    let st = s.doc().unwrap();
    assert!(st.is_dirty() && st.history.undo.is_empty(), "a change made by the open is no undo step but marks the document modified");

    let (s, r) = open(json!({"cmykPolicy": "preserve"}), json!({}));
    assert_eq!(r["colorProfiles"]["cmyk"]["action"], "kept", "{r}");
    assert_eq!(tag(&s).as_deref(), Some(other_cmyk()));
    assert!(!s.doc().unwrap().is_dirty());

    let (s, r) = open(json!({"cmykPolicy": "off"}), json!({}));
    assert_eq!(r["colorProfiles"]["cmyk"]["action"], "dropped", "{r}");
    assert_eq!(tag(&s), None);
    assert_eq!(swatch_color(&s, "Press"), Some(press), "dropping the profile keeps the numbers");

    let (s, r) = open(json!({"cmykPolicy": "convert", "askOpenMismatch": true}), json!({"askProfiles": true}));
    let questions = r["profileQuestions"].as_array().cloned().unwrap_or_default();
    assert!(questions.iter().any(|q| q["model"] == "cmyk" && q["kind"] == "mismatch" && q["document"] == other_cmyk()), "{r}");
    assert_eq!((tag(&s).as_deref(), swatch_color(&s, "Press")), (Some(other_cmyk()), Some(press)), "asking applies no policy");
    assert!(!s.doc().unwrap().is_dirty());
}

#[test]
fn paste_converts_between_documents_of_different_profiles_and_asking_pastes_nothing() {
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].clone();
    let copied = s.execute("object.color", &json!({"color": {"c": 60, "m": 10, "y": 0, "k": 0}, "ids": [frame]})).unwrap()["swatch"]
        .as_str()
        .unwrap()
        .to_string();
    let numbers = swatch_color(&s, &copied).unwrap();
    s.execute("selection.set", &json!({"ids": [frame]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
    let pasted = |s: &mut Session| {
        let r = s.execute("edit.paste", &json!({})).unwrap();
        let id = r["ids"][0].as_u64().unwrap();
        let fill = fill_of(s, id);
        swatch_color(s, &fill).unwrap()
    };

    s.execute("color.settings", &json!({"cmykPolicy": "preserve"})).unwrap();
    let kept = pasted(&mut s);
    assert_eq!(kept, numbers, "Preserve Embedded Profiles pastes the numbers");
    s.execute("color.settings", &json!({"cmykPolicy": "convert"})).unwrap();
    let converted = pasted(&mut s);
    assert_ne!(converted, kept, "Convert pastes the colour converted into this document's profile");

    s.execute("color.settings", &json!({"askPasteMismatch": true})).unwrap();
    let counts = |s: &Session| {
        let st = s.doc().unwrap();
        (st.doc.spreads[0].items.len(), st.history.undo.len())
    };
    let before = counts(&s);
    let r = s.execute("edit.paste", &json!({"askProfiles": true})).unwrap();
    assert_eq!(r["profileQuestion"]["cmyk"]["from"], other_cmyk(), "{r}");
    assert_eq!(counts(&s), before, "asking pastes nothing");

    // Paste in Place, Paste Into and a paste at a text caret ask the same.
    let empty = s.execute("frame.create", &json!({"rect": [300, 72, 400, 172]})).unwrap()["id"].clone();
    let story = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400], "content": "text", "text": "ab"})).unwrap()["story"].clone();
    let before = counts(&s);
    for (id, params) in [("edit.pasteInPlace", json!({"askProfiles": true})), ("edit.pasteInto", json!({"id": empty, "askProfiles": true}))] {
        let r = s.execute(id, &params).unwrap();
        assert_eq!(r["profileQuestion"]["cmyk"]["from"], other_cmyk(), "{id}: {r}");
        assert_eq!(counts(&s), before, "{id}: asking pastes nothing");
    }
    s.execute("text.select", &json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
    let r = s.execute("edit.paste", &json!({"askProfiles": true})).unwrap();
    assert_eq!(r["profileQuestion"]["cmyk"]["from"], other_cmyk(), "at a text caret: {r}");
    assert!(r.get("anchored").is_none(), "asking anchors nothing: {r}");
}

/// Formatted text copied from a document of another profile follows the paste policy as objects
/// do, at a text caret and as a new text frame: asking pastes nothing and leaves the selected text,
/// and Convert converts the colour of the text.
#[test]
fn formatted_text_paste_asks_and_converts_like_an_object_paste() {
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    s.execute("swatch.create", &json!({"name": "Press", "color": {"c": 60, "m": 10, "y": 0, "k": 0}})).unwrap();
    let numbers = swatch_color(&s, "Press").unwrap();
    let from = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "inked"})).unwrap()["story"].clone();
    s.execute("text.select", &json!({"story": from, "anchor": 0, "focus": 5})).unwrap();
    s.execute("type.char", &json!({"attrs": {"fill": "Press"}})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap()["text"].clone();

    s.execute("file.new", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
    s.execute("color.settings", &json!({"cmykPolicy": "preserve", "askPasteMismatch": true})).unwrap();
    let to = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "keep"})).unwrap()["story"].clone();
    let story = designcraft_doc::StoryId(to.as_u64().unwrap());
    let text = |s: &Session| s.doc().unwrap().doc.story(story).unwrap().text.clone();
    let before = text(&s);
    s.execute("text.select", &json!({"story": to, "anchor": 0, "focus": 4})).unwrap();
    let r = s.execute("edit.paste", &json!({"askProfiles": true})).unwrap();
    assert_eq!(r["profileQuestion"]["cmyk"]["from"], other_cmyk(), "at a text caret: {r}");
    assert_eq!(text(&s), before, "asking replaces no selected text");

    s.execute("selection.set", &json!({"ids": []})).unwrap();
    let items = |s: &Session| s.doc().unwrap().doc.spreads[0].items.len();
    let frames = items(&s);
    let r = s.execute("edit.paste", &json!({"askProfiles": true, "text": copied})).unwrap();
    assert_eq!(r["profileQuestion"]["cmyk"]["from"], other_cmyk(), "without an insertion point: {r}");
    assert_eq!(items(&s), frames, "asking adds no text frame");

    s.execute("text.select", &json!({"story": to, "anchor": 0, "focus": 4})).unwrap();
    s.execute("edit.paste", &json!({"askProfiles": true, "profiles": {"cmyk": "convert"}})).unwrap();
    assert!(text(&s).contains("inked") && !text(&s).contains("keep"), "the answer pastes over the selection");
    assert_ne!(swatch_color(&s, "Press").unwrap(), numbers, "Convert converts the colour of the text");
}

/// The document of `s` as `file.openBytes` takes it.
fn encoded(s: &Session) -> String {
    designcraft_engine::cmd::base64_encode(&designcraft_engine::cmd::to_bytes(&s.doc().unwrap().doc).unwrap())
}

#[test]
fn a_package_opens_under_the_policies_and_discard_untags_a_matching_profile() {
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk()})).unwrap();
    let other = encoded(&s);
    s.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
    let matching = encoded(&s);
    let tag = |s: &Session| s.doc().unwrap().doc.color_profiles.cmyk.as_ref().map(|t| t.name.clone());

    let mut t = Session::new();
    t.execute("color.settings", &json!({"cmykPolicy": "convert"})).unwrap();
    let r = t.execute("file.openPackage", &json!({"files": [{"path": "Press/press.designcraft", "base64": other}]})).unwrap();
    assert_eq!(r["colorProfiles"]["cmyk"]["action"], "converted", "{r}");
    assert_eq!(tag(&t), Some(cms::working().cmyk));

    let r = t.execute("file.openBytes", &json!({"name": "matching", "base64": matching, "profiles": {"cmyk": "discard"}})).unwrap();
    assert_eq!(r["colorProfiles"]["cmyk"]["action"], "dropped", "{r}");
    assert_eq!(tag(&t), None, "an explicit discard untags even the working space");
}

#[test]
fn converting_gives_gradient_stops_of_a_tint_the_tint_of_the_converted_base() {
    use designcraft_color::Swatch;
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("swatch.create", &json!({"name": "Press", "color": {"c": 60, "m": 10, "y": 0, "k": 0}})).unwrap();
    s.edit(|d, _| {
        d.swatches.push(Swatch {
            name: "Press Half".into(),
            value: SwatchValue::Tint { base: "Press".into(), tint: 0.5 },
            locked: false,
            named: true,
            hidden: false,
        });
        Ok(())
    })
    .unwrap();
    let stops = json!([{"location": 0, "swatch": "Press Half"}, {"location": 100, "color": {"c": 0, "m": 0, "y": 0, "k": 100}}]);
    s.execute("swatch.create", &json!({"name": "Fade", "gradient": {"stops": stops}})).unwrap();
    let stop = |s: &Session| match &s.doc().unwrap().doc.swatch("Fade").unwrap().value {
        SwatchValue::Gradient { gradient } => gradient.stops[0].color,
        other => panic!("{other:?}"),
    };
    let tint = |s: &Session| s.doc().unwrap().doc.resolve_color("Press Half", 1.0).unwrap();
    let before = stop(&s);
    s.execute("color.assignProfiles", &json!({"cmyk": other_cmyk(), "convert": true})).unwrap();
    assert_ne!(tint(&s), before, "the tint follows its converted base");
    assert_eq!(stop(&s), tint(&s), "the stop shows the tint as it is now");
}

/// `doc` with an ICC asset of `bytes` named `name`, returning its id.
fn icc_asset(doc: &mut Document, name: &str, bytes: Vec<u8>) -> u64 {
    let id = AssetId(doc.alloc());
    doc.add_asset(Asset::icc_profile(id, name, bytes)).0
}

/// Hostile `colorProfiles`: a document opens whatever its tags say, and a tag no profile can be
/// read for is reported missing.
#[test]
fn hostile_document_profiles_open_and_are_reported_missing() {
    let _settings = colormgmt::lock_settings();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let blank = (*s.doc().unwrap().doc).clone();
    let valid = cms::profile_icc(cms::COATED_FOGRA39).unwrap().to_bytes().to_vec();
    let long = "x".repeat(10_000);
    let control = "\u{0}\u{7}\n\u{1b}[31m\u{7f}".to_string();
    let cases: [(&str, String, Option<Vec<u8>>); 5] = [
        ("cmyk", "FND-CMS Hostile Truncated".into(), Some(valid[..valid.len() / 3].to_vec())),
        ("cmyk", "FND-CMS Hostile Empty".into(), Some(Vec::new())),
        ("rgb", cms::COATED_FOGRA39.into(), None),
        ("cmyk", long, None),
        ("rgb", control, None),
    ];
    for (model, name, bytes) in cases {
        let mut doc = blank.clone();
        let asset = bytes.map(|b| icc_asset(&mut doc, &name, b));
        let tag = Some(DocProfile { name: name.clone(), asset });
        if model == "rgb" {
            doc.color_profiles.rgb = tag;
        } else {
            doc.color_profiles.cmyk = tag;
        }
        let base64 = designcraft_engine::cmd::base64_encode(&designcraft_engine::cmd::to_bytes(&doc).unwrap());
        let mut t = Session::new();
        // The settings that read the most: every policy converts and every question is on.
        t.execute("color.settings", &json!({"rgbPolicy": "convert", "cmykPolicy": "convert", "askOpenMismatch": true, "askOpenMissing": true}))
            .unwrap();
        let r = t.execute("file.openBytes", &json!({"name": "hostile", "base64": base64, "askProfiles": true})).unwrap();
        let shown: String = name.chars().take(40).collect();
        assert_eq!(r["colorProfiles"][model]["action"], "missing", "{model} {shown:?}");
        let profiles = t.execute("color.documentProfiles", &json!({})).unwrap();
        assert!(profiles["missing"].as_array().unwrap().iter().any(|m| m == name.as_str()), "{model} {shown:?}");
        assert_eq!(profiles[format!("{model}Effective")], json!(if model == "rgb" { cms::working().rgb } else { cms::working().cmyk }));
    }
}
