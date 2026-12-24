//! Edit › Color Settings: the working spaces, conversion intent, black-point compensation,
//! colour management on or off, the policies and Ask toggles (process-wide); loading ICC
//! profiles; Edit › Assign Profiles: a document's own profiles and intents.

use std::sync::Arc;

use designcraft_color::cms::{self, ColorSettings, DocProfile, DocProfiles, Intent, Policy, ProfileKind};
use designcraft_doc::{Asset, AssetId};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::{Result, Session, presets};

/// The first preset (built-ins, then user presets) that `st` equals, by `presets::matches`.
fn matching_preset(s: &Session, st: &ColorSettings) -> Option<String> {
    presets::names::<ColorSettings>(s).into_iter().map(|l| l.name).find(|name| presets::matches(s, name, st))
}

fn state(s: &Session) -> Value {
    let st = cms::working();
    json!({
        "preset": matching_preset(s, &st),
        "rgb": st.rgb,
        "cmyk": st.cmyk,
        "intent": st.intent.id(),
        "bpc": st.bpc,
        "enabled": st.enabled,
        "rgbPolicy": st.rgb_policy.id(),
        "cmykPolicy": st.cmyk_policy.id(),
        "askOpenMismatch": st.ask_open_mismatch,
        "askPasteMismatch": st.ask_paste_mismatch,
        "askOpenMissing": st.ask_open_missing,
        "engine": "craft-cms",
        "profiles": cms::profiles(),
    })
}

fn policy(p: &Value, key: &str) -> Result<Option<Policy>> {
    str_param(p, key).map(|v| Policy::parse(v).ok_or_else(|| bad("color.settings", format!("unknown policy `{v}`")))).transpose()
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    // A named preset applies first; the other params then override it.
    let mut st: ColorSettings = match str_param(p, "preset") {
        Some(name) => presets::get::<ColorSettings>(s, name).ok_or_else(|| bad("color.settings", format!("unknown preset `{name}`")))?,
        None => cms::working(),
    };
    if let Some(v) = str_param(p, "rgb") {
        st.rgb = v.to_string();
    }
    if let Some(v) = str_param(p, "cmyk") {
        st.cmyk = v.to_string();
    }
    if let Some(v) = str_param(p, "intent") {
        st.intent = Intent::parse(v).ok_or_else(|| bad("color.settings", format!("unknown intent `{v}`")))?;
    }
    if let Some(v) = p.get("bpc").and_then(Value::as_bool) {
        st.bpc = v;
    }
    if let Some(v) = p.get("enabled").and_then(Value::as_bool) {
        st.enabled = v;
    }
    if let Some(v) = policy(p, "rgbPolicy")? {
        if v == Policy::PreserveNumbers {
            return Err(bad("color.settings", "Preserve Numbers applies to CMYK only"));
        }
        st.rgb_policy = v;
    }
    if let Some(v) = policy(p, "cmykPolicy")? {
        st.cmyk_policy = v;
    }
    for (key, field) in [
        ("askOpenMismatch", &mut st.ask_open_mismatch),
        ("askPasteMismatch", &mut st.ask_paste_mismatch),
        ("askOpenMissing", &mut st.ask_open_missing),
    ] {
        if let Some(v) = p.get(key).and_then(Value::as_bool) {
            *field = v;
        }
    }
    cms::set_working(&st).map_err(|e| bad("color.settings", e.to_string()))?;
    s.sync_color();
    Ok(state(s))
}

/// A colour model's name in messages.
fn model_name(kind: ProfileKind) -> &'static str {
    if kind == ProfileKind::Rgb { "RGB" } else { "CMYK" }
}

/// The kind of profile `name` is, `None` for a name no profile has. A name the built-in Coated
/// FOGRA39 profile stands in for is a CMYK profile.
fn profile_kind(name: &str) -> Option<ProfileKind> {
    cms::profiles()
        .into_iter()
        .find(|i| i.name == name)
        .map(|i| i.kind)
        .or_else(|| cms::same_profile(ProfileKind::Cmyk, name, name).map(|_| ProfileKind::Cmyk))
}

/// The tag a `rgb`/`cmyk` param asks for: `null` discards it, `"working"` is the working space
/// now, anything else must name a profile of that kind. An unchanged name keeps the tag as it is.
fn tag_param(v: &Value, kind: ProfileKind, working: &str, old: &Option<DocProfile>) -> Result<Option<DocProfile>> {
    const ID: &str = "color.assignProfiles";
    let name = match v {
        Value::Null => return Ok(None),
        Value::String(s) if s == "working" => working.to_string(),
        Value::String(s) => s.clone(),
        other => return Err(bad(ID, format!("bad `{}`: {other} (a profile name, \"working\" or null)", model_name(kind).to_lowercase()))),
    };
    if let Some(t) = old.as_ref().filter(|t| t.name == name) {
        return Ok(Some(t.clone()));
    }
    match profile_kind(&name) {
        Some(k) if k == kind => Ok(Some(DocProfile { name, asset: None })),
        Some(_) => Err(bad(ID, format!("`{name}` is not {} profile", if kind == ProfileKind::Rgb { "an RGB" } else { "a CMYK" }))),
        None => Err(bad(ID, format!("unknown {} profile `{name}`", model_name(kind)))),
    }
}

/// An intent param: one of the four, or `"settings"`/`null` for the Color Settings intent.
fn intent_param(v: &Value) -> Result<Option<Intent>> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if s == "settings" => Ok(None),
        Value::String(s) => Intent::parse(s).map(Some).ok_or_else(|| bad("color.assignProfiles", format!("unknown intent `{s}`"))),
        other => Err(bad("color.assignProfiles", format!("unknown intent `{other}`"))),
    }
}

/// The ICC bytes to keep with the document for tag `name`: a loaded profile's, unless over
/// `MAX_ICC_BYTES` (the name alone is kept then). Built-in profiles need none.
pub(crate) fn icc_to_embed(name: &str) -> Option<Arc<Vec<u8>>> {
    let loaded = cms::profiles().into_iter().any(|i| i.name == name && !i.builtin);
    let bytes = cms::profile_icc(name).filter(|_| loaded)?.to_bytes();
    (bytes.len() <= designcraft_images::colour::MAX_ICC_BYTES).then_some(bytes)
}

/// `color.documentProfiles`: the document's tags and intents, what they resolve to, and the tag
/// names no profile has.
fn document_profiles(s: &mut Session) -> Result<Value> {
    let st = s.doc()?;
    let (doc, uid) = (st.doc.clone(), st.uid);
    crate::colormgmt::register_assets(&mut s.color, uid, &doc);
    let working = cms::working();
    let d = &doc.color_profiles;
    let (effective, missing) = working.for_document(d);
    let intent = |i: Option<Intent>| i.map_or("settings", |i| i.id());
    Ok(json!({
        "rgb": d.rgb.as_ref().map(|t| &t.name),
        "cmyk": d.cmyk.as_ref().map(|t| &t.name),
        "rgbEffective": effective.rgb,
        "cmykEffective": effective.cmyk,
        "solidIntent": intent(d.solid_intent),
        "imageIntent": intent(d.image_intent),
        "blendIntent": intent(d.blend_intent),
        "missing": missing,
        "enabled": working.enabled,
    }))
}

/// `color.assignProfiles`: tag the document; numbers stay unless `convert`.
fn assign(s: &mut Session, p: &Value) -> Result<Value> {
    let working = cms::working();
    let old: DocProfiles = s.doc()?.doc.color_profiles.clone();
    let mut new = old.clone();
    if let Some(v) = p.get("rgb") {
        new.rgb = tag_param(v, ProfileKind::Rgb, &working.rgb, &old.rgb)?;
    }
    if let Some(v) = p.get("cmyk") {
        new.cmyk = tag_param(v, ProfileKind::Cmyk, &working.cmyk, &old.cmyk)?;
    }
    for (key, field) in [("solidIntent", &mut new.solid_intent), ("imageIntent", &mut new.image_intent), ("blendIntent", &mut new.blend_intent)] {
        if let Some(v) = p.get(key) {
            *field = intent_param(v)?;
        }
    }
    let models = convert_param(p.get("convert"))?;
    if new == old {
        return document_profiles(s);
    }
    let from = cms::for_document(&old);
    let st = s.doc_mut()?;
    let doc = Arc::make_mut(&mut st.doc);
    for tag in [&mut new.rgb, &mut new.cmyk].into_iter().flatten() {
        if tag.asset.is_none()
            && let Some(bytes) = icc_to_embed(&tag.name)
        {
            let id = AssetId(doc.alloc());
            tag.asset = Some(doc.add_asset(Asset::icc_profile(id, &tag.name, bytes.to_vec())).0);
        }
    }
    doc.color_profiles = new;
    if models.rgb || models.cmyk {
        let to = cms::for_document(&doc.color_profiles);
        crate::colormgmt::convert_document_colors(doc, &from, &to, models);
    }
    // A new document state: a recovery checkpoint of the old profiles is out of date.
    st.bump_revision();
    document_profiles(s)
}

/// `convert`: `true` converts both models, `{rgb?, cmyk?}` only the ones set, so one call can
/// convert one model and keep the other's numbers.
fn convert_param(v: Option<&Value>) -> Result<crate::colormgmt::Models> {
    let flag = |v: Option<&Value>| match v {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad("color.assignProfiles", "`convert` must be true, false or {rgb?, cmyk?}")),
    };
    match v {
        Some(Value::Object(m)) => Ok(crate::colormgmt::Models { rgb: flag(m.get("rgb"))?, cmyk: flag(m.get("cmyk"))? }),
        v => {
            let both = flag(v)?;
            Ok(crate::colormgmt::Models { rgb: both, cmyk: both })
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            noundo "color.settings",
            "Color Settings",
            [],
            None,
            "{rgb?: working RGB profile, cmyk?: working CMYK profile, intent?: perceptual|relative|saturation|absolute, bpc?: bool, enabled?: bool (colour management on; off: sRGB and Device CMYK, profiles ignored), rgbPolicy?: off|preserve|convert, cmykPolicy?: off|preserve|preserveNumbers|convert, askOpenMismatch?: bool, askPasteMismatch?: bool, askOpenMissing?: bool, preset?: name of a Color Settings preset (applies first; the other params override it)} → {preset: the preset the settings equal, or null, rgb, cmyk, intent, bpc, enabled, rgbPolicy, cmykPolicy, askOpenMismatch, askPasteMismatch, askOpenMissing, engine, profiles} — the working settings; documents' own profiles apply on top of them",
            always,
            set
        ),
        cmd!(
            "color.assignProfiles",
            "Assign Profiles",
            [],
            None,
            "{rgb?: profile name|\"working\"|null, cmyk?: profile name|\"working\"|null, solidIntent?: perceptual|relative|saturation|absolute|settings, imageIntent?: same, blendIntent?: same, convert?: bool|{rgb?: bool, cmyk?: bool} (default false: colour numbers stay, their look changes; true: process colours of both models are converted so they look the same; an object converts only the models set)} → as color.documentProfiles — the document's own profiles and intents; an absent key keeps its value, null discards the profile (the working space applies), \"working\" assigns the working space now, \"settings\" uses the Color Settings intent",
            has_doc,
            assign
        ),
        cmd!(
            query "color.documentProfiles",
            "Document Profiles",
            [],
            None,
            "{} → {rgb: name|null, cmyk: name|null, rgbEffective, cmykEffective, solidIntent, imageIntent, blendIntent (each an intent or \"settings\"), missing: [profile names not available], enabled: bool}",
            has_doc,
            |s, _p| document_profiles(s)
        ),
        cmd!(noundo "color.loadProfile", "Load Profile…", [], None, "{path} — an ICC profile (.icc/.icm) to use as a working space or proof target", always, |_s, p| {
            let path = str_param(p, "path").ok_or_else(|| bad("color.loadProfile", "`path` required"))?;
            #[cfg(not(target_arch = "wasm32"))]
            {
                let bytes = crate::io::read_file(path).map_err(|e| bad("color.loadProfile", e))?;
                let info = cms::register_icc(&bytes, None).map_err(|e| bad("color.loadProfile", e.to_string()))?;
                Ok(json!(info))
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = path;
                Err(bad("color.loadProfile", "no file system on the web"))
            }
        }),
        cmd!(query "color.convert", "Convert Color", [], None, "{color: {model: rgb, r, g, b} | {model: cmyk, c, m, y, k} | {model: gray, k}, to: rgb|cmyk|gray|lab} — through the document's colour spaces (the working spaces without a document)", always, |s, p| {
            let c: designcraft_color::Color = serde_json::from_value(p.get("color").cloned().unwrap_or_default()).map_err(|e| bad("color.convert", e.to_string()))?;
            // The document's own profiles and solid colour intent apply. Without a document, the
            // working spaces: `cms::active` may still be another session's tagged document.
            let a = s.active().map_or_else(|| cms::for_document(&DocProfiles::default()), |st| cms::for_document(&st.doc.color_profiles));
            let intent = a.settings().intent;
            Ok(match str_param(p, "to").unwrap_or("rgb") {
                "lab" => {
                    let l = a.lab(&c);
                    json!({"l": l.l, "a": l.a, "b": l.b, "outOfGamut": a.out_of_gamut(&c)})
                }
                "cmyk" => json!(a.convert(&c, cms::Model::Cmyk, intent)),
                "gray" => json!(a.convert(&c, cms::Model::Gray, intent)),
                _ => json!(a.convert(&c, cms::Model::Rgb, intent)),
            })
        }),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn color_settings_report_convert_and_validate() {
        // The settings are process-wide: this test only re-applies the current ones, so tests
        // rendering in parallel aren't affected, and holds the lock of tests that change them.
        let _settings = crate::colormgmt::lock_settings();
        let mut s = Session::new();
        let before = s.execute("color.settings", &json!({})).unwrap();
        assert!(before["profiles"].as_array().unwrap().len() >= 6);
        let cyan = json!({"color": {"model": "cmyk", "c": 1.0, "m": 0.0, "y": 0.0, "k": 0.0}, "to": "rgb"});
        let rgb = s.execute("color.convert", &cyan).unwrap();
        assert_eq!(rgb["model"], "rgb");
        assert!(rgb["r"].as_f64().unwrap() < 0.3 && rgb["b"].as_f64().unwrap() > 0.7, "{rgb}");
        let lab = s.execute("color.convert", &json!({"color": {"model": "rgb", "r": 0.0, "g": 1.0, "b": 0.0}, "to": "lab"})).unwrap();
        assert_eq!(lab["outOfGamut"], true, "pure RGB green is outside the press gamut");
        let again = s
            .execute("color.settings", &json!({"rgb": before["rgb"], "cmyk": before["cmyk"], "intent": before["intent"], "bpc": before["bpc"]}))
            .unwrap();
        assert_eq!(again["cmyk"], before["cmyk"]);
        assert!(s.execute("color.settings", &json!({"cmyk": "Nope"})).is_err());
        assert!(s.execute("color.settings", &json!({"intent": "sideways"})).is_err());
        assert_eq!(s.execute("color.settings", &json!({})).unwrap()["cmyk"], before["cmyk"], "a failed change leaves the settings");
    }

    /// A session without a document converts through the working spaces, even while the shared
    /// active context is another session's tagged document.
    #[test]
    fn convert_without_a_document_ignores_another_sessions_document() {
        use designcraft_color::cms;
        let _settings = crate::colormgmt::lock_settings();
        let cyan = json!({"color": {"model": "cmyk", "c": 0.6, "m": 0.1, "y": 0.0, "k": 0.0}, "to": "rgb"});
        let mut fresh = Session::new();
        let working = fresh.execute("color.convert", &cyan).unwrap();
        let mut other = Session::new();
        other.execute("file.new", &json!({})).unwrap();
        let tag = if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK };
        other.execute("color.assignProfiles", &json!({"cmyk": tag})).unwrap();
        let tagged = other.execute("color.convert", &cyan).unwrap();
        assert_ne!(tagged, working, "the tagged document converts through its own CMYK profile");
        assert_eq!(fresh.execute("color.convert", &cyan).unwrap(), working);
    }
}
