//! Object › Effects (and the Effects panel's fx button): InDesign's Effects dialog. Transparency
//! and every effect in one window: the list on the left (a checkbox turns an effect on, a click on
//! its name shows its settings and turns it on), the settings on the right in the document's
//! units, Preview on the page while it is open, and OK as one undo step (`object.effects`). Settings For
//! chooses the level shown (Object, Stroke, Fill, Text or Graphic); the draft keeps every level, and OK
//! applies the levels that changed in that one step.

use designcraft_doc::Level;
use serde_json::{Value, json};

use crate::DesignApp;
use crate::dialogs::Dialog;

/// The dialog's id.
pub const ID: &str = "effects";
/// The params a previewing dialog shows on the page. Its interaction is open while it is set, until
/// a gesture replaces it: the field stays set then, so the update that finds the gesture over can
/// turn Preview off.
const PREVIEWED: &str = "_previewed";
/// The uid of the document the dialog opened on: its `ids` are that document's objects.
const DOC: &str = "_doc";
/// The status line while a document other than the dialog's is active.
const OTHER_DOCUMENT: &str =
    "The objects the dialog opened on are in another document. Switch back to that document to preview or apply the effects.";
/// The status line once the dialog's document is closed.
const DOCUMENT_CLOSED: &str = "The document the dialog opened on is closed.";
/// The dialog's objects as they were when it opened: `[identity_epoch, hash of the objects]`.
/// File › Revert keeps the uid and replaces the document, and Undo puts back the id counter, so
/// after either a stored id can name another object.
const DOC_STATE: &str = "_docState";
/// The status line once the dialog's document was reverted or changed after the dialog opened.
const DOCUMENT_CHANGED: &str = "The document changed after the dialog opened. Cancel and open the dialog again.";

/// The dialog's pages: (key in `Effects` JSON, label). Transparency is the object's own.
pub const PAGES: [(&str, &str); 10] = [
    ("transparency", "Transparency"),
    ("dropShadow", "Drop Shadow"),
    ("innerShadow", "Inner Shadow"),
    ("outerGlow", "Outer Glow"),
    ("innerGlow", "Inner Glow"),
    ("bevel", "Bevel and Emboss"),
    ("satin", "Satin"),
    ("feather", "Basic Feather"),
    ("directionalFeather", "Directional Feather"),
    ("gradientFeather", "Gradient Feather"),
];

/// The first effect a level has, in the dialog's order: the page a level row of the Effects panel
/// opens on (Enter or a double click). None without effects.
pub fn first_page(e: &designcraft_doc::Effects) -> Option<&'static str> {
    let on = [
        ("dropShadow", e.drop_shadow.on),
        ("innerShadow", e.inner_shadow.on),
        ("outerGlow", e.outer_glow.on),
        ("innerGlow", e.inner_glow.on),
        ("bevel", e.bevel.on),
        ("satin", e.satin.on),
        ("feather", e.feather > 0.0),
        ("directionalFeather", e.directional_feather.on),
        ("gradientFeather", e.gradient_feather.on),
    ];
    on.iter().find(|p| p.1).map(|p| p.0)
}

/// The pages whose feathers fade from the frame's edge on the Stroke and Text levels.
const FEATHER_PAGES: [&str; 3] = ["feather", "directionalFeather", "gradientFeather"];
/// The note those pages show while the Stroke or Text level is shown.
pub(crate) const FEATHER_NOTE: &str = "On the Stroke and Text levels, feathers fade from the frame's edge.";

/// A level's name: a group's object level is its Group.
pub(crate) fn level_label(level: Level, group: bool) -> &'static str {
    if group && level == Level::Object { "Group" } else { level.label() }
}

/// A level's caption in the Effects panel's rows ("Fill:").
pub(crate) fn level_caption(level: Level, group: bool) -> &'static str {
    match level {
        Level::Object if group => "Group:",
        Level::Object => "Object:",
        Level::Stroke => "Stroke:",
        Level::Fill => "Fill:",
        Level::Text => "Text:",
        Level::Graphic => "Graphic:",
    }
}

/// One level's values across the selected objects, as `object.levels` reports them: `None` where they differ.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LevelValues {
    pub(crate) level: Level,
    pub(crate) opacity: Option<f32>,
    pub(crate) blend: Option<designcraft_color::BlendMode>,
    /// The effects turned on (`dropShadow`, …).
    pub(crate) effects: Option<Vec<String>>,
}

impl LevelValues {
    /// Whether some selected object has effects on this level (mixed effects count: one of them has some).
    pub(crate) fn has_effects(&self) -> bool {
        self.effects.as_ref().is_none_or(|e| !e.is_empty())
    }
}

/// The selection's levels: those every selected object has, in panel order, and each level's values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LevelsInfo {
    pub(crate) available: Vec<Level>,
    pub(crate) levels: Vec<LevelValues>,
}

impl LevelsInfo {
    pub(crate) fn values(&self, level: Level) -> Option<&LevelValues> {
        self.levels.iter().find(|v| v.level == level)
    }
}

/// A blend mode as `object.levels` writes it (`ColorBurn`).
fn blend_of(v: &Value) -> Option<designcraft_color::BlendMode> {
    v.as_str().and_then(designcraft_color::BlendMode::parse)
}

/// The selection's levels, read with the `object.levels` query (the engine resolves a text selection to its frames).
/// None without a document or a selection that has levels.
pub(crate) fn levels_info(app: &mut DesignApp) -> Option<LevelsInfo> {
    let v = app.session.execute("object.levels", &json!({})).ok()?;
    if v["count"].as_u64().unwrap_or(0) == 0 {
        return None;
    }
    let available: Vec<Level> = v["available"].as_array()?.iter().filter_map(|l| l.as_str().and_then(Level::parse)).collect();
    let levels = v["levels"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| {
                    Some(LevelValues {
                        level: r["level"].as_str().and_then(Level::parse)?,
                        opacity: r["opacity"].as_f64().map(|o| o as f32),
                        blend: blend_of(&r["blend"]),
                        effects: r["effects"].as_array().map(|e| e.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(LevelsInfo { available, levels })
}

/// The objects the panel and the dialog act on: the selected objects, or with the Type tool the frames showing the
/// caret or the selected text.
pub(crate) fn targets(app: &DesignApp) -> Vec<designcraft_doc::ItemId> {
    designcraft_engine::cmd::text_frame_options_frames(&app.session)
}

/// The page an effect command opens (Object › Effects › Drop Shadow…, its shortcut).
pub fn page_of_command(id: &str) -> Option<&'static str> {
    Some(match id {
        "object.dropShadow" => "dropShadow",
        "object.innerShadow" => "innerShadow",
        "object.outerGlow" => "outerGlow",
        "object.innerGlow" => "innerGlow",
        "object.bevel" => "bevel",
        "object.satin" => "satin",
        "object.feather" => "feather",
        "object.directionalFeather" => "directionalFeather",
        "object.gradientFeather" => "gradientFeather",
        _ => return None,
    })
}

/// The status line when Effects is chosen while the document has an action in progress.
const FINISH_INTERACTION: &str = "Finish the action in progress before you open Effects.";

/// Open the dialog on `page` for the selected objects at the Effects panel's current level, the
/// page's effect turned on (as InDesign does when an effect is chosen from a menu). Nothing
/// selected: a status message. While the document has an action in progress (a gesture, or the
/// preview of a dialog in another document), the dialog does not open, the status line says why
/// and the reason is returned. The preview of the open dialog in this document ends first, as the
/// dialog is replaced.
pub fn open(app: &mut DesignApp, page: &str) -> Result<(), String> {
    // The current level follows the selection here too, for a menu choice made before the panel showed it.
    if let Some(info) = levels_info(app) {
        let (text, content) =
            app.session.active().map(|st| (st.selection.items.is_empty() && st.selection.text.is_some(), st.selection.content)).unwrap_or_default();
        let doc = app.session.active().map(|st| st.identity_epoch);
        app.ui.follow_effects_level(doc, text, content, &info.available);
    }
    let level = app.ui.effects_level;
    open_at(app, Some(page), level)
}

/// Open the dialog as [`open`] does, showing `level` (the first level the selection has when it
/// lacks that one) and `page`, or with `None` that level's first applied effect (a level row of
/// the panel opened), else Transparency.
pub fn open_at(app: &mut DesignApp, page: Option<&str>, level: Level) -> Result<(), String> {
    let Some(st) = app.session.active() else { return Err("no document open".into()) };
    if st.interaction.is_some() && !crate::dialogs::open_dialog_owns_interaction(app) {
        app.status(crate::i18n::tr(&app.ui.language, FINISH_INTERACTION).to_string());
        return Err(FINISH_INTERACTION.into());
    }
    let targets = targets(app);
    if targets.first().and_then(|i| st.doc.item(*i)).is_some() {
        // The object's effects are read as they are, not as the open dialog's preview shows them.
        crate::dialogs::end_open_dialog_preview(app);
    }
    let Some(st) = app.session.active() else { return Err("no document open".into()) };
    let ids: Vec<u64> = targets.iter().map(|i| i.0).collect();
    let Some(it) = targets.first().and_then(|i| st.doc.item(*i)).cloned() else {
        app.status(crate::i18n::tr(&app.ui.language, "Select an object.").to_string());
        return Err("Select an object.".into());
    };
    let (uid, state, content) = (st.uid, doc_state(st, &ids), st.selection.content);
    let available: Vec<Level> =
        levels_info(app).map(|info| info.available).filter(|a| !a.is_empty()).unwrap_or_else(|| it.levels_available(content).to_vec());
    let level = if available.contains(&level) { level } else { available.first().copied().unwrap_or_default() };
    // Every level the selection has, as the first object has it; the one shown is also the dialog's `fx`, `opacity`
    // and `blend`, which its pages edit.
    let levels: serde_json::Map<String, Value> = available
        .iter()
        .map(|l| {
            let t = it.transparency(*l).unwrap_or_default();
            (l.id().to_owned(), json!({"opacity": t.opacity, "blend": t.blend.label(), "fx": effects_json(&t.effects)}))
        })
        .collect();
    let asked = page.is_some();
    let page = match page {
        Some(page) => PAGES.iter().find(|p| p.0 == page).map_or("transparency", |p| p.0),
        None => it.transparency(level).and_then(|t| first_page(&t.effects)).unwrap_or("transparency"),
    };
    let shown = levels.get(level.id()).cloned().unwrap_or(Value::Null);
    let fields = json!({"ids": ids, "levels": levels, "level": level.id(), "group": it.is_group(), "fx": shown["fx"],
        "opacity": shown["opacity"], "blend": shown["blend"], "preview": true, "page": page});
    let mut d = Dialog::new(ID, fields);
    d.fields.insert(DOC.into(), json!(uid));
    d.fields.insert(DOC_STATE.into(), state);
    d.fields.insert(OPENED.into(), Value::Object(levels));
    if let Some(fx) = d.fields.get_mut("fx") {
        turn_on(fx, page);
    }
    // A page the caller asked for turns its effect on for every object; the page shown by
    // default is one the first object already has on, which the others keep as they are.
    if asked {
        mark_switched(&mut d, page);
    }
    crate::dialogs::replace_dialog(app, d);
    Ok(())
}

/// Every level as the dialog opened on it, to tell which ones the draft changed.
const OPENED: &str = "_opened";

/// The settings the user edited, each as its level and its path in that level's draft:
/// `["fill", "fx", "dropShadow", "size"]`, `["object", "opacity"]`, `["text", "blend"]`. The
/// dialog opens on the first object's values, so an edit that ends on the value that object has
/// leaves the draft equal to what it opened with; [`params`] still sends each edited setting, for
/// the other objects of the selection.
const EDITED: &str = "_edited";

/// Records that the user edited `path` (`["fx", "dropShadow", "size"]`, `["opacity"]`) on the
/// shown level. Only a draft with opened values keeps the record; one without them (Object Style
/// Options' shape) is sent whole.
pub(crate) fn mark_edited(d: &mut Dialog, path: &[&str]) {
    if path.is_empty() || !d.fields.contains_key(OPENED) {
        return;
    }
    let level = d.fields.get("level").and_then(Value::as_str).unwrap_or("object").to_owned();
    let key: Value = std::iter::once(level.as_str()).chain(path.iter().copied()).map(Value::from).collect();
    if let Some(all) = d.fields.entry(EDITED).or_insert_with(|| json!([])).as_array_mut()
        && !all.contains(&key)
    {
        all.push(key);
    }
}

/// Control callers can round-trip the complete `fx` draft or supply a partial patch. For a
/// complete object, only its changed leaves are edits; for a partial object, each supplied leaf
/// is an explicit edit, even when equal to the first object's value.
pub(crate) fn mark_control_fx(d: &mut Dialog, value: &Value) {
    fn leaves<'a>(value: &'a Value, current: &Value, opened: &Value, explicit: bool, path: &mut Vec<&'a str>, edits: &mut Vec<Vec<&'a str>>) {
        if let Some(fields) = value.as_object() {
            let explicit = explicit || opened.as_object().is_some_and(|all| all.keys().any(|k| !fields.contains_key(k)));
            for (key, child) in fields {
                path.push(key);
                leaves(child, current.get(key).unwrap_or(&opened[key]), &opened[key], explicit, path, edits);
                path.pop();
            }
        } else if explicit || value != current {
            edits.push(path.clone());
        }
    }

    if !value.is_object() {
        return;
    }
    let level = d.fields.get("level").and_then(Value::as_str).unwrap_or("object");
    let Some(opened) = d.fields.get(OPENED).and_then(|all| all.get(level)) else { return };
    let mut edits = Vec::new();
    leaves(value, d.fields.get("fx").unwrap_or(&opened["fx"]), &opened["fx"], false, &mut vec!["fx"], &mut edits);
    for path in edits {
        mark_edited(d, &path);
    }
}

/// Records the user's switch of `page`'s effect on or off on the shown level (by its box, by
/// choosing it, or by opening the dialog on it): an edit of its `on`, or of Basic Feather's width.
fn mark_switched(d: &mut Dialog, page: &str) {
    match page {
        "transparency" => {}
        "feather" => mark_edited(d, &["fx", "feather"]),
        _ => mark_edited(d, &["fx", page, "on"]),
    }
}

/// The draft of every level, the shown one as its pages have it (`fx`, `opacity`, `blend`). A
/// draft without levels (Object Style Options' shape) is the object level alone.
fn draft_levels(d: &Dialog) -> serde_json::Map<String, Value> {
    let mut levels = d.fields.get("levels").and_then(Value::as_object).cloned().unwrap_or_default();
    let shown = d.fields.get("level").and_then(Value::as_str).unwrap_or("object").to_owned();
    let field = |k: &str| d.fields.get(k).cloned().unwrap_or(Value::Null);
    levels.insert(shown, json!({"opacity": field("opacity"), "blend": field("blend"), "fx": field("fx")}));
    levels
}

/// Shows the level `to` of the draft: the shown one keeps its edits in `levels`, and `to` becomes
/// the `fx`, `opacity` and `blend` the pages edit.
fn show_level(d: &mut Dialog, to: &str) {
    let mut levels = draft_levels(d);
    let Some(next) = levels.get(to).cloned() else { return };
    for k in ["fx", "opacity", "blend"] {
        d.fields.insert(k.into(), next[k].clone());
    }
    levels.remove(to);
    let mut kept = d.fields.get("levels").and_then(Value::as_object).cloned().unwrap_or_default();
    kept.extend(levels);
    d.fields.insert("levels".into(), Value::Object(kept));
    d.fields.insert("level".into(), json!(to));
}

/// Every effect's settings, those still at their defaults included (the document leaves them out).
pub(crate) fn effects_json(e: &designcraft_doc::Effects) -> Value {
    use designcraft_doc::{Bevel, DirectionalFeather, DropShadow, FeatherOptions, GradientFeather, InnerGlow, InnerShadow, OuterGlow, Satin};
    let mut fx = serde_json::to_value(e).unwrap_or_else(|_| json!({}));
    let defaults = [
        ("dropShadow", serde_json::to_value(DropShadow::default())),
        ("innerShadow", serde_json::to_value(InnerShadow::default())),
        ("outerGlow", serde_json::to_value(OuterGlow::default())),
        ("innerGlow", serde_json::to_value(InnerGlow::default())),
        ("bevel", serde_json::to_value(Bevel::default())),
        ("satin", serde_json::to_value(Satin::default())),
        ("directionalFeather", serde_json::to_value(DirectionalFeather::default())),
        ("gradientFeather", serde_json::to_value(GradientFeather::default())),
        ("featherOptions", serde_json::to_value(FeatherOptions::default())),
    ];
    for (k, v) in defaults {
        if !fx[k].is_object()
            && let Ok(v) = v
        {
            fx[k] = v;
        }
    }
    fx
}

/// Turn the effect of `page` on, as choosing it does (Basic Feather: its default width).
pub(crate) fn turn_on(fx: &mut Value, page: &str) {
    match page {
        "transparency" => {}
        "feather" => {
            if fx["feather"].as_f64().unwrap_or(0.0) <= 0.0 {
                fx["feather"] = json!(9.0);
            }
        }
        _ => {
            if fx[page].is_object() {
                fx[page]["on"] = json!(true);
            }
        }
    }
}

pub(crate) fn is_on(fx: &Value, page: &str) -> bool {
    match page {
        "transparency" => true,
        "feather" => fx["feather"].as_f64().unwrap_or(0.0) > 0.0,
        _ => fx[page]["on"].as_bool().unwrap_or(false),
    }
}

/// Turns the effect of `page` on (as choosing it does) or off: Basic Feather off is no width.
pub(crate) fn switch(fx: &mut Value, page: &str, on: bool) {
    if on {
        turn_on(fx, page);
    } else if page == "feather" {
        fx["feather"] = json!(0.0);
    } else {
        fx[page]["on"] = json!(false);
    }
}

/// The `object.effects` params the dialog stands for: the levels whose draft differs from how the
/// dialog opened on them or that the user edited, each with only the effect settings, opacity and
/// blend mode that differ or were edited. The dialog opens on the first object's values, so a
/// setting the user left alone stays as each object has it, and one the user edited is set on
/// every object, also where it ended on the first object's value. A level the dialog has no opened
/// values for gets all three.
pub fn params(d: &Dialog) -> Value {
    let opened = d.fields.get(OPENED).and_then(Value::as_object);
    let edited: Vec<Vec<&str>> = d
        .fields
        .get(EDITED)
        .and_then(Value::as_array)
        .map(|all| all.iter().filter_map(Value::as_array).map(|path| path.iter().filter_map(Value::as_str).collect()).collect())
        .unwrap_or_default();
    let levels: serde_json::Map<String, Value> = draft_levels(d)
        .into_iter()
        .filter_map(|(k, v)| {
            let Some(was) = opened.and_then(|o| o.get(&k)) else {
                let p = json!({"effects": v["fx"].clone(), "opacity": v["opacity"].as_f64().unwrap_or(1.0), "blend": v["blend"].as_str().unwrap_or("Normal")});
                return Some((k, p));
            };
            let diff = changed_fields(&v, was).unwrap_or(Value::Null);
            let mut p = serde_json::Map::new();
            for (from, to) in [("fx", "effects"), ("opacity", "opacity"), ("blend", "blend")] {
                if let Some(x) = diff.get(from) {
                    p.insert(to.into(), x.clone());
                }
            }
            // A setting the user edited is sent as the draft has it, even when that is the first object's value.
            for path in &edited {
                let Some((level, path)) = path.split_first() else { continue };
                let Some((field, inner)) = path.split_first() else { continue };
                let to = match *field {
                    "fx" => "effects",
                    "opacity" | "blend" => *field,
                    _ => continue,
                };
                if *level != k {
                    continue;
                }
                let now = inner.iter().fold(&v[*field], |at, key| &at[*key]);
                if now.is_null() {
                    continue;
                }
                let mut at = p.entry(to).or_insert(Value::Null);
                for key in inner {
                    if !at.is_object() {
                        *at = json!({});
                    }
                    at = &mut at[*key];
                }
                *at = now.clone();
            }
            (!p.is_empty()).then_some((k, Value::Object(p)))
        })
        .collect();
    let mut p = json!({"ids": d.fields.get("ids").cloned().unwrap_or(json!([])), "levels": levels});
    if let Some(a) = d.fields.get(GLOBAL_LIGHT).and_then(Value::as_f64) {
        p["globalLight"] = json!(a);
    }
    p
}

/// The fields of `now` that differ from `was`, objects compared field by field; None when nothing
/// differs.
fn changed_fields(now: &Value, was: &Value) -> Option<Value> {
    match (now, was) {
        (Value::Object(n), Value::Object(w)) => {
            let diff: serde_json::Map<String, Value> =
                n.iter().filter_map(|(k, v)| changed_fields(v, w.get(k).unwrap_or(&Value::Null)).map(|x| (k.clone(), x))).collect();
            (!diff.is_empty()).then_some(Value::Object(diff))
        }
        _ => (now != was).then(|| now.clone()),
    }
}

/// Whether `params` change anything: a level or the global light.
fn changes(p: &Value) -> bool {
    p["levels"].as_object().is_some_and(|l| !l.is_empty()) || p.get("globalLight").is_some()
}

/// The global light angle as changed in the dialog (an Angle field with Use Global Light on).
const GLOBAL_LIGHT: &str = "globalLight";

/// The document state and the objects a dialog's ids name (see [`DOC_STATE`]), read from the
/// document without a preview or gesture on top. A selection change leaves it as it was.
fn doc_state(st: &designcraft_engine::DocState, ids: &[u64]) -> Value {
    use std::hash::{Hash, Hasher};
    let doc = st.interaction.as_ref().map_or(&st.doc, |it| &it.doc);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for id in ids {
        match doc.item(designcraft_doc::ItemId(*id)).map(serde_json::to_string) {
            Some(Ok(s)) => s.hash(&mut h),
            // A missing object, or one that cannot be written, never matches.
            _ => return Value::Null,
        }
    }
    json!([st.identity_epoch, h.finish()])
}

/// The ids the dialog applies its effects to.
fn ids(d: &Dialog) -> Vec<u64> {
    d.fields.get("ids").and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_u64).collect())
}

/// The document state `[identity_epoch, revision]` (without a preview on top) at which the
/// dialog's objects last matched [`DOC_STATE`]: a redraw at the same state does not compare them
/// again.
const DOC_CHECKED: &str = "_docChecked";

fn revision_key(st: &designcraft_engine::DocState) -> Value {
    json!([st.identity_epoch, st.interaction.as_ref().map_or(st.revision, |it| it.revision)])
}

/// Why the dialog's objects cannot be reached: another document is active, the dialog's document
/// is closed, or it was reverted or its objects changed since the dialog opened. None while the
/// dialog's document is active with its objects as they were.
fn other_document(app: &DesignApp, d: &Dialog) -> Option<&'static str> {
    let uid = d.fields.get(DOC).and_then(Value::as_u64)?;
    if let Some(st) = app.session.active().filter(|st| st.uid == uid) {
        if d.fields.get(DOC_CHECKED) == Some(&revision_key(st)) {
            return None;
        }
        let now = doc_state(st, &ids(d));
        return (now.is_null() || d.fields.get(DOC_STATE) != Some(&now)).then_some(DOCUMENT_CHANGED);
    }
    Some(if app.session.documents().iter().any(|st| st.uid == uid) { OTHER_DOCUMENT } else { DOCUMENT_CLOSED })
}

/// Apply: the preview goes and the settings are made once, as one undo step. While another
/// document is active, the dialog's document is closed, or it was reverted or its objects changed
/// since the dialog opened, the dialog stays open with the reason on the status line and nothing
/// changes.
pub fn confirm(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    if let Some(e) = other_document(app, d) {
        let mut d = d.clone();
        d.fields.insert("status".into(), json!(e));
        app.ui.dialog = Some(d);
        return Err(e.into());
    }
    if d.fields.contains_key(PREVIEWED) {
        // The preview goes from the document it is shown in.
        crate::dialogs::end_dialog_preview(app, &mut d.clone());
    }
    let p = params(d);
    // OK with nothing changed closes the dialog without an undo step.
    if !changes(&p) {
        return Ok(Value::Null);
    }
    app.run("object.effects", p)
}

/// Preview on: the effects show on the page (redone when a value changes); off: they go. The
/// dialog records the document and interaction its preview is in, so Undo and Redo end it first.
/// While a document other than the dialog's is active, the dialog's document is closed, or it was
/// reverted or its objects changed since the dialog opened, nothing is previewed and the status
/// line says why.
fn preview(app: &mut DesignApp, d: &mut Dialog) {
    let elsewhere = other_document(app, d);
    if elsewhere.is_none() {
        if let Some(st) = app.session.active() {
            d.fields.insert(DOC_CHECKED.into(), revision_key(st));
        }
        if matches!(d.fields.get("status").and_then(Value::as_str), Some(OTHER_DOCUMENT | DOCUMENT_CHANGED)) {
            d.fields.remove("status");
        }
    }
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.fields.get("preview").and_then(Value::as_bool).unwrap_or(false) {
        if shown.is_some() || d.fields.contains_key(crate::dialogs::PREVIEW_DOC) {
            crate::dialogs::end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        crate::dialogs::clear_preview_replaced(d);
        if let Some(e) = elsewhere {
            d.fields.insert("status".into(), json!(e));
        }
        return;
    }
    if elsewhere == Some(DOCUMENT_CLOSED) {
        // The helper drops a preview the closed document took with it; the closed document's
        // reason stays on the status line, also while another document has an action in progress.
        crate::dialogs::preview_in_other_document(app, d);
        d.fields.insert("status".into(), json!(DOCUMENT_CLOSED));
        return;
    }
    if crate::dialogs::preview_in_other_document(app, d) {
        return;
    }
    // The ids are the dialog's document's: the preview is not shown in another one.
    if let Some(e) = elsewhere {
        d.fields.insert("status".into(), json!(e));
        return;
    }
    let p = params(d);
    if shown.as_ref() == Some(&p) {
        return;
    }
    if shown.is_none() {
        if let Err(e) = app.session.begin_interaction("Effects") {
            d.fields.insert("status".into(), json!(e.to_string()));
            return;
        }
        crate::dialogs::record_preview_owner(app, d);
    }
    match app.session.preview("object.effects", p.clone()) {
        Ok(()) => d.fields.remove("status"),
        Err(e) => d.fields.insert("status".into(), json!(e.to_string())),
    };
    d.fields.insert(PREVIEWED.into(), p);
}

/// A number of `fx` at `path` (`["dropShadow", "distance"]`).
fn num(d: &Dialog, path: &[&str]) -> f64 {
    let mut v = d.fields.get("fx").unwrap_or(&Value::Null);
    for k in path {
        v = &v[*k];
    }
    v.as_f64().unwrap_or(0.0)
}

/// The user's edit of `fx` at `path` (`["dropShadow", "size"]`): writes `value` there and records
/// the edit for [`params`]. Only the user's edits come through here.
fn set(d: &mut Dialog, path: &[&str], value: Value) {
    let Some((last, parents)) = path.split_last() else { return };
    let Some(mut v) = d.fields.get_mut("fx") else { return };
    for k in parents {
        if !v[*k].is_object() {
            v[*k] = json!({});
        }
        v = &mut v[*k];
    }
    v[*last] = value;
    let edited: Vec<&str> = std::iter::once("fx").chain(path.iter().copied()).collect();
    mark_edited(d, &edited);
}

/// `deg` turned into the dial's range, −180 (exclusive) to 180°.
fn wrap_angle(deg: f64) -> f64 {
    let a = (deg + 180.0).rem_euclid(360.0) - 180.0;
    if a <= -180.0 { 180.0 } else { a }
}

/// One line per applied level, as in InDesign's summary: "OBJECT: Normal 100%; Drop Shadow",
/// "FILL: Multiply 40%; (no effects)". The first level (Object, or a placed graphic's Graphic)
/// always has its line; the others have one when they aren't Normal 100 % without effects.
fn summary(lang: &str, d: &Dialog) -> String {
    let group = d.fields.get("group").and_then(Value::as_bool).unwrap_or(false);
    let levels = draft_levels(d);
    let mut lines = Vec::new();
    for level in Level::ALL {
        let Some(v) = levels.get(level.id()) else { continue };
        let blend = v["blend"].as_str().unwrap_or("Normal");
        let opacity = v["opacity"].as_f64().unwrap_or(1.0);
        let on: Vec<String> = PAGES.iter().skip(1).filter(|p| is_on(&v["fx"], p.0)).map(|p| crate::i18n::tr(lang, p.1).to_string()).collect();
        if !lines.is_empty() && on.is_empty() && blend == "Normal" && opacity >= 1.0 - 5e-4 {
            continue;
        }
        let effects = if on.is_empty() { crate::i18n::tr(lang, "(no effects)").to_string() } else { on.join(", ") };
        let name = crate::i18n::tr(lang, level_label(level, group)).to_uppercase();
        lines.push(format!("{name}: {} {:.0}%; {effects}", crate::i18n::tr(lang, blend), opacity * 100.0));
    }
    lines.join("\n")
}

/// The Effects dialog's form under the framework's dialog host.
pub(crate) const FORM: crate::dialogs::framework::Form = crate::dialogs::framework::Form::new(form::show).width(720.0);

/// The Effects dialog on the framework's components, and the controls its pages share with Object Style Options,
/// which shows the same effect pages. Every control edits the dialog's draft only; OK and Cancel stay the host's.
pub(crate) mod form {
    use super::{
        FEATHER_NOTE, FEATHER_PAGES, GLOBAL_LIGHT, PAGES, is_on, level_label, mark_edited, mark_switched, num, preview, set, show_level, summary,
        switch, turn_on,
    };
    use crate::DesignApp;
    use crate::dialogs::Dialog;
    use craft_behavior::{
        Codec, ColumnKey, ColumnWidth, DisplayOrder, EditEvents, ItemSource, NotAValue, Selection, SelectionChange, Value as Bindable,
    };
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{
        ActivateOn, Bind, CollectionEvent, ColumnSpec, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
    };
    use craft_ui_widgets::display::{Shade, Text};
    use craft_ui_widgets::form::{Field, FieldGroup};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::{List, ListRow};
    use craft_ui_widgets::pickers::Select;
    use craft_ui_widgets::runtime::env::{Label, UnitKind};
    use craft_ui_widgets::style::TypeRole;
    use craft_ui_widgets::text::{NumberField, StepArrows, TextField};
    use craft_ui_widgets::value_drag::AngleDial;
    use designcraft_geom::{Unit, format_measure, units::parse_measure};
    use egui::{AsIdSalt, Ui};
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::ops::RangeInclusive;
    use std::rc::Rc;

    /// The value after a control's `events`, when they changed `before`.
    pub(crate) fn edited<T: Bindable>(events: EditEvents<T>, before: T) -> Option<T> {
        let mut next = before.clone();
        for event in events {
            event.apply(&mut next);
        }
        (next != before).then_some(next)
    }

    /// A length in points in the document's own spelling ("1p6", "0.0972 in"). The framework's length fields have no
    /// pica or cicero spelling, so these fields read and write the measure format every other DesignCraft field uses.
    #[derive(Clone, Copy)]
    struct Measure {
        unit: Unit,
        range: Option<(f64, f64)>,
    }

    impl Codec for Measure {
        type Value = f64;

        fn format(&self, v: &f64) -> String {
            format_measure(*v, self.unit)
        }

        fn parse(&self, text: &str, _start: &f64) -> Result<f64, NotAValue> {
            let v = parse_measure(text, self.unit).map_err(|_| NotAValue)?;
            if !v.is_finite() {
                return Err(NotAValue);
            }
            Ok(self.range.map_or(v, |(min, max)| v.clamp(min, max)))
        }
    }

    /// The width a measure field asks for, in characters: a compact field that holds "0.0972 in" or "0p6.062", beside
    /// the number fields (percentages, the angle) rather than the full field length. The field's shortest length still
    /// applies, so it stays a little wider than a number cell, as the native dialog's measures were.
    const MEASURE_CHARS: u16 = 9;

    /// A measure field named `label` over `points`, in the document's `unit`; the new value once it is edited.
    pub(crate) fn measure(ui: &mut Ui, salt: impl AsIdSalt, label: &str, points: f64, unit: Unit, range: Option<(f64, f64)>) -> Option<f64> {
        // The step halves before the field, as the dialog's number fields have.
        let (mut stepped, mut out) = (None, None);
        Row::new().id_salt(salt).show(ui, |ui, _| {
            let id = ui.make_persistent_id("effects_measure_steps");
            stepped = crate::framework_transform::measure_steps(ui, id, label, unit, true);
            let shown = TextField::with_codec(label.to_owned(), Bind::given(points), Measure { unit, range })
                .id_salt("effects_measure_field")
                .width_chars(MEASURE_CHARS)
                .show(ui);
            out = Some(shown.events);
        });
        if let Some(by) = stepped {
            let next = points + by;
            let next = range.map_or(next, |(min, max)| next.clamp(min, max));
            return ((next - points).abs() > 1e-9).then_some(next);
        }
        edited(out?, points)
    }

    /// A number field named `label` over `value`, in `kind`, kept in `range` and written with at most `decimals`.
    pub(crate) fn number(
        ui: &mut Ui,
        salt: impl AsIdSalt,
        label: &str,
        value: f64,
        kind: UnitKind,
        range: RangeInclusive<f64>,
        decimals: usize,
    ) -> Option<f64> {
        let field = NumberField::new(label.to_owned(), Bind::given(Some(value)))
            .id_salt(salt)
            .unit_kind(kind)
            .range(range)
            .step(1.0)
            .step_arrows(StepArrows::Leading);
        let field = if decimals == 0 { field.snap_typed(true).fixed_decimals(0) } else { field };
        let out = field.commit_decimals(decimals).show(ui);
        edited(out.edit.events, Some(value)).flatten().filter(|v| v.is_finite())
    }

    /// A check box labelled `label` over `value`; the new value once it is toggled.
    pub(crate) fn check(ui: &mut Ui, salt: impl AsIdSalt, label: &str, value: bool) -> Option<bool> {
        let out = Checkbox::new(Bind::given(value)).label(label.to_owned()).id_salt(salt).show(ui);
        edited(out.events, value)
    }

    /// A select named `label` over `value` among `entries`; the new value once one is picked.
    pub(crate) fn choose<T: Bindable>(ui: &mut Ui, salt: impl AsIdSalt, label: &str, value: T, entries: &[Entry<T>]) -> Option<T> {
        let out = Select::new(label.to_owned(), Bind::given(value.clone()), entries).id_salt(salt).show(ui);
        edited(out.events, value)
    }

    /// The level a style or the Effects dialog sets effects for, among `levels` (id and label), showing `current`: the
    /// level picked. Disabled, it shows the level and takes no pick (Object Style Options, which sets the object level
    /// only).
    pub(crate) fn level(ui: &mut Ui, salt: impl AsIdSalt, label: &str, levels: &[(String, String)], current: &str, enabled: bool) -> Option<String> {
        let entries: Vec<Entry<String>> = levels.iter().map(|(id, name)| Entry::new(id.clone(), name.clone())).collect();
        let out = Select::new(label.to_owned(), Bind::given(current.to_owned()), &entries).id_salt(salt).enabled(enabled).show(ui);
        edited(out.events, current.to_owned()).filter(|_| enabled)
    }

    /// The column of the effect list's on boxes, and the column of its effect names.
    const ON: ColumnKey = ColumnKey::new("on");
    const NAME: ColumnKey = ColumnKey::new("name");

    /// The rows of the effect list: each page's key, its name, and whether its effect is on (`None` for Transparency,
    /// the object's own, which has no box).
    struct Rows(Vec<(String, String, Option<bool>)>);

    impl DisplayOrder<String> for Rows {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn key(&self, at: usize) -> String {
            self.0.get(at).map(|row| row.0.clone()).unwrap_or_default()
        }

        fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
            self.0.get(at).map(|row| std::borrow::Cow::Borrowed(row.1.as_str()))
        }
    }

    impl ItemSource<String> for Rows {}

    /// What the effect list asked for in one pass: the page to show, and the boxes flipped, in order.
    #[derive(Default)]
    struct Picked {
        page: Option<String>,
        switched: Vec<(String, bool)>,
    }

    /// The effect list, as InDesign's (and as New Object Style's page lists): the row of the effect `shown` is selected, and
    /// each effect but Transparency has its on box before its name. A click on a row, the arrow keys and Enter show its
    /// page. The box is a real check box in the row's on cell, with the check box's own press (a click on it flips it, a
    /// press dragged away does not) and its own key stop (Forward from the row).
    fn effect_list(ui: &mut Ui, label: String, rows: &Rows, shown: &str) -> Picked {
        let selection = if rows.0.iter().any(|row| row.0 == shown) { Selection::single(shown.to_owned()) } else { Selection::default() };
        let columns = vec![ColumnSpec::new(ON, Label::Empty, ColumnWidth::Toggle), ColumnSpec::new(NAME, Label::Empty, ColumnWidth::Content)];
        let flipped: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
        let out = List::<String>::new(label)
            .id_salt("effects_pages")
            .select(SelectMode::Single)
            .activate(ActivateOn::Click)
            .allow_empty(false)
            .header(false)
            .sizing(Sizing::Content)
            .natural_height(true)
            .columns(columns)
            .selection(Bind::given(selection))
            .show_items(ui, rows, &mut |key, icx| {
                let Some((_, name, on)) = rows.0.iter().find(|row| row.0 == *key) else { return ListRow::spacer() };
                // The on column holds a cell on every row (empty on Transparency's), so each name stands in the name column.
                let row = ListRow::new(name.clone()).cells(icx.cells()).cell(ON, "");
                let Some(before) = *on else { return row };
                let (page, flipped) = (key.clone(), flipped.clone());
                // The box is named by its effect ("Drop Shadow"); its label shows no text in a cell.
                let on = Checkbox::new(Bind::given(before)).label(name.clone()).id_salt(("effects", "include", key.clone()));
                row.cell_field(ON, on, move |out| {
                    if let Some(next) = edited(out.events, before) {
                        flipped.borrow_mut().push((page, next));
                    }
                })
            });
        let mut picked = Picked { page: None, switched: flipped.take() };
        for event in out.events {
            match event {
                CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                    if let Some(key) = keys.last() {
                        picked.page = Some(key.clone());
                    }
                }
                CollectionEvent::Activate(key) => picked.page = Some(key),
                _ => {}
            }
        }
        picked
    }

    /// A heading over a group of fields and the group, named by it.
    fn section(ui: &mut Ui, title: String, mut fields: impl FnMut(&mut Ui)) {
        Text::new(title.clone()).role(TypeRole::BodyStrong).show(ui);
        FieldGroup::new(title).show(ui, |ui, _| fields(ui));
    }

    /// A labelled field holding one control.
    fn field(ui: &mut Ui, label: &str, mut control: impl FnMut(&mut Ui)) {
        Field::new(label.to_owned()).show(ui, |ui, _| control(ui));
    }

    /// The value of `fx` at `path`.
    fn fx<'a>(d: &'a Dialog, path: &[&str]) -> &'a Value {
        let mut v = d.fields.get("fx").unwrap_or(&Value::Null);
        for k in path {
            v = &v[*k];
        }
        v
    }

    /// A distance of `fx` at `path`, in the document's unit (stored in points).
    fn distance(ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str, unit: Unit) {
        if let Some(v) = measure(ui, ("fx", path.join(".")), label, num(d, path), unit, Some((0.0, 10_000.0))) {
            set(d, path, json!(v));
        }
    }

    /// An opacity of `fx` at `path` (0–1, shown as %).
    fn percent_of_one(ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str) {
        if let Some(v) = number(ui, ("fx", path.join(".")), label, (num(d, path) * 100.0).round(), UnitKind::Percent, 0.0..=100.0, 0) {
            set(d, path, json!(v / 100.0));
        }
    }

    /// A percentage of `fx` at `path`, kept in `range`.
    fn percent(ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str, range: RangeInclusive<f64>) {
        if let Some(v) = number(ui, ("fx", path.join(".")), label, num(d, path), UnitKind::Percent, range, 0) {
            set(d, path, json!(v));
        }
    }

    /// A flag of `fx` at `path`.
    fn flag(ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str) {
        if let Some(v) = check(ui, ("fx", path.join(".")), label, fx(d, path).as_bool().unwrap_or(false)) {
            set(d, path, json!(v));
        }
    }

    /// The effect's own angle at `path`, or with Use Global Light (`own` false) the document's global light angle:
    /// editing it then changes that one, for every effect that uses it. The dial and the field both edit it.
    fn angle(ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str, own: bool, global: f64) {
        let value = if own { num(d, path) } else { global };
        let salt = path.join(".");
        let mut next = None;
        Row::new().id_salt(("fx_angle", salt.clone())).show(ui, |ui, _| {
            let dial = AngleDial::new(Bind::given(value)).label(label.to_owned()).id_salt(("fx_dial", salt.clone())).show(ui);
            if let Some(v) = edited(dial.events, value) {
                next = Some(v);
            }
            if let Some(v) = number(ui, ("fx_degrees", salt.clone()), label, value, UnitKind::Degrees, -180.0..=180.0, 1) {
                next = Some(v);
            }
        });
        if let Some(v) = next.map(super::wrap_angle) {
            if own {
                set(d, path, json!(v));
            } else {
                d.fields.insert(GLOBAL_LIGHT.into(), json!(v));
            }
        }
    }

    /// Distance and angle as an X (`y_axis` false) or Y offset: InDesign's, the shadow falls away from the light.
    /// Editing an offset sets the distance and (without Global Light) the angle.
    fn offset(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, unit: Unit, global: f64, y_axis: bool) {
        let gl = fx(d, &[key, "globalLight"]).as_bool().unwrap_or(false);
        let a = if gl { global } else { num(d, &[key, "angle"]) }.to_radians();
        let dist = num(d, &[key, "distance"]);
        let (x, y) = (-dist * a.cos(), dist * a.sin());
        let shown = if y_axis { y } else { x };
        let Some(v) = measure(ui, ("fx_offset", key.to_owned(), y_axis), label, shown, unit, None) else { return };
        let (x, y) = if y_axis { (x, v) } else { (v, y) };
        set(d, &[key, "distance"], json!(x.hypot(y)));
        if !gl {
            set(d, &[key, "angle"], json!(y.atan2(-x).to_degrees()));
        }
    }

    /// The document the dialog's values belong to: the one the Effects dialog opened on (None once
    /// it is closed), or the active one for a dialog that records none (Object Style Options).
    pub(crate) fn dialog_doc<'a>(app: &'a DesignApp, d: &Dialog) -> Option<&'a designcraft_engine::DocState> {
        match d.fields.get(super::DOC).and_then(Value::as_u64) {
            Some(uid) => app.session.documents().iter().find(|st| st.uid == uid),
            None => app.session.active(),
        }
    }

    /// A swatch of the document at `path` of `fx`, picked by name.
    fn swatch(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str) {
        let cur = fx(d, path).as_str().unwrap_or("[Black]").to_owned();
        let entries: Vec<Entry<String>> = dialog_doc(app, d).map_or_else(Vec::new, |st| {
            st.doc.swatches.iter().filter(|w| !w.hidden || w.name == cur).map(|w| Entry::new(w.name.clone(), w.name.clone())).collect()
        });
        if let Some(name) = choose(ui, ("fx", path.join(".")), label, cur, &entries) {
            set(d, path, json!(name));
        }
    }

    /// A blend mode of `fx` at `key` (shadows start Multiply, glows Screen), by its document name.
    fn mode(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, tr: &dyn Fn(&str) -> String) {
        let fallback = if key.ends_with("Glow") { "Screen" } else { "Multiply" };
        let name = |m: &designcraft_color::BlendMode| serde_json::to_value(m).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        let cur = fx(d, &[key, "mode"]).as_str().unwrap_or(fallback).to_owned();
        let entries: Vec<Entry<String>> = designcraft_color::BlendMode::ALL.iter().map(|m| Entry::new(name(m), tr(m.label()))).collect();
        if let Some(m) = choose(ui, ("fx_mode", key.to_owned()), label, cur, &entries) {
            set(d, &[key, "mode"], json!(m));
        }
    }

    /// A choice of `fx` at `path` among `options` (value, label), shown as `fallback` while unset.
    fn option(ui: &mut Ui, d: &mut Dialog, path: &[&str], label: &str, options: &[(Value, &str)], fallback: Value, tr: &dyn Fn(&str) -> String) {
        let cur = match fx(d, path) {
            Value::Null => fallback,
            v => v.clone(),
        };
        let entries: Vec<Entry<Value>> = options.iter().map(|(v, l)| Entry::new(v.clone(), tr(l))).collect();
        if let Some(v) = choose(ui, ("fx", path.join(".")), label, cur, &entries) {
            set(d, path, v);
        }
    }

    /// The settings of `page`, as the native page shows them: the same fields, in the document's unit.
    pub(crate) fn page(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, page: &str) {
        let lang = app.ui.language.as_str();
        let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
        let unit = dialog_doc(app, d).map_or(Unit::Points, |st| st.doc.settings.horizontal_units);
        // The global light angle as the dialog will set it (an edit in it shows at once).
        let global =
            d.fields.get(GLOBAL_LIGHT).and_then(Value::as_f64).unwrap_or_else(|| dialog_doc(app, d).map_or(120.0, |st| st.doc.settings.global_light));
        let title = PAGES.iter().find(|p| p.0 == page).map_or("Transparency", |p| p.1);
        Stack::new().id_salt(("fx_page", page.to_owned())).fill_width().show(ui, |ui, _| {
            Text::new(tr(title)).role(TypeRole::Heading).show(ui);
            match page {
                "transparency" => section(ui, tr("Basic Blending"), |ui| {
                    Row::new().show(ui, |ui, _| {
                        field(ui, &tr("Mode:"), |ui| {
                            let cur = d.fields.get("blend").and_then(Value::as_str).unwrap_or("Normal").to_owned();
                            let entries: Vec<Entry<String>> =
                                designcraft_color::BlendMode::ALL.iter().map(|m| Entry::new(m.label().to_owned(), tr(m.label()))).collect();
                            if let Some(m) = choose(ui, "fx_blend", &tr("Mode:"), cur, &entries) {
                                d.fields.insert("blend".into(), json!(m));
                                mark_edited(d, &["blend"]);
                            }
                        });
                        field(ui, &tr("Opacity:"), |ui| {
                            let o = d.fields.get("opacity").and_then(Value::as_f64).unwrap_or(1.0);
                            if let Some(v) = number(ui, "fx_opacity", &tr("Opacity:"), (o * 100.0).round(), UnitKind::Percent, 0.0..=100.0, 0) {
                                d.fields.insert("opacity".into(), json!(v / 100.0));
                                mark_edited(d, &["opacity"]);
                            }
                        });
                    });
                }),
                "dropShadow" | "innerShadow" => {
                    let key = page;
                    section(ui, tr("Blending"), |ui| {
                        field(ui, &tr("Mode:"), |ui| mode(ui, d, key, &tr("Mode:"), &tr));
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Color:"), |ui| swatch(app, ui, d, &[key, "color"], &tr("Color:")));
                            field(ui, &tr("Opacity:"), |ui| percent_of_one(ui, d, &[key, "opacity"], &tr("Opacity:")));
                        });
                    });
                    section(ui, tr("Position"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Distance:"), |ui| distance(ui, d, &[key, "distance"], &tr("Distance:"), unit));
                            field(ui, &tr("X Offset:"), |ui| offset(ui, d, key, &tr("X Offset:"), unit, global, false));
                        });
                        Row::new().show(ui, |ui, _| {
                            let gl = fx(d, &[key, "globalLight"]).as_bool().unwrap_or(false);
                            field(ui, &tr("Angle:"), |ui| angle(ui, d, &[key, "angle"], &tr("Angle:"), !gl, global));
                            field(ui, &tr("Y Offset:"), |ui| offset(ui, d, key, &tr("Y Offset:"), unit, global, true));
                        });
                        flag(ui, d, &[key, "globalLight"], &tr("Use Global Light"));
                    });
                    section(ui, tr("Options"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Size:"), |ui| distance(ui, d, &[key, "size"], &tr("Size:"), unit));
                            if key == "dropShadow" {
                                field(ui, &tr("Spread:"), |ui| percent(ui, d, &[key, "spread"], &tr("Spread:"), 0.0..=100.0));
                            } else {
                                field(ui, &tr("Choke:"), |ui| percent(ui, d, &[key, "choke"], &tr("Choke:"), 0.0..=100.0));
                            }
                        });
                    });
                }
                "outerGlow" | "innerGlow" => {
                    let key = page;
                    section(ui, tr("Blending"), |ui| {
                        field(ui, &tr("Mode:"), |ui| mode(ui, d, key, &tr("Mode:"), &tr));
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Color:"), |ui| swatch(app, ui, d, &[key, "color"], &tr("Color:")));
                            field(ui, &tr("Opacity:"), |ui| percent_of_one(ui, d, &[key, "opacity"], &tr("Opacity:")));
                        });
                    });
                    section(ui, tr("Options"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Size:"), |ui| distance(ui, d, &[key, "size"], &tr("Size:"), unit));
                            if key == "outerGlow" {
                                field(ui, &tr("Spread:"), |ui| percent(ui, d, &[key, "spread"], &tr("Spread:"), 0.0..=100.0));
                            } else {
                                field(ui, &tr("Choke:"), |ui| percent(ui, d, &[key, "choke"], &tr("Choke:"), 0.0..=100.0));
                            }
                        });
                        if key == "innerGlow" {
                            Row::new().show(ui, |ui, _| {
                                field(ui, &tr("Technique:"), |ui| {
                                    let options = [(json!("softer"), "Softer"), (json!("precise"), "Precise")];
                                    option(ui, d, &["innerGlow", "technique"], &tr("Technique:"), &options, json!("softer"), &tr);
                                });
                                field(ui, &tr("Source:"), |ui| {
                                    let options = [(json!(false), "Edge"), (json!(true), "Center")];
                                    option(ui, d, &["innerGlow", "center"], &tr("Source:"), &options, json!(false), &tr);
                                });
                            });
                        }
                    });
                }
                "bevel" => {
                    section(ui, tr("Structure"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Size:"), |ui| distance(ui, d, &["bevel", "size"], &tr("Size:"), unit));
                            field(ui, &tr("Depth:"), |ui| percent(ui, d, &["bevel", "depth"], &tr("Depth:"), 1.0..=1000.0));
                        });
                    });
                    section(ui, tr("Shading"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            let gl = fx(d, &["bevel", "globalLight"]).as_bool().unwrap_or(false);
                            field(ui, &tr("Angle:"), |ui| angle(ui, d, &["bevel", "angle"], &tr("Angle:"), !gl, global));
                            flag(ui, d, &["bevel", "globalLight"], &tr("Use Global Light"));
                        });
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Highlight:"), |ui| swatch(app, ui, d, &["bevel", "highlight"], &tr("Highlight:")));
                            field(ui, &tr("Opacity:"), |ui| percent_of_one(ui, d, &["bevel", "highlightOpacity"], &tr("Opacity:")));
                        });
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Shadow:"), |ui| swatch(app, ui, d, &["bevel", "shadow"], &tr("Shadow:")));
                            field(ui, &tr("Opacity:"), |ui| percent_of_one(ui, d, &["bevel", "shadowOpacity"], &tr("Opacity:")));
                        });
                    });
                }
                "satin" => {
                    section(ui, tr("Blending"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Color:"), |ui| swatch(app, ui, d, &["satin", "color"], &tr("Color:")));
                            field(ui, &tr("Opacity:"), |ui| percent_of_one(ui, d, &["satin", "opacity"], &tr("Opacity:")));
                        });
                    });
                    section(ui, tr("Options"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Angle:"), |ui| angle(ui, d, &["satin", "angle"], &tr("Angle:"), true, global));
                            field(ui, &tr("Distance:"), |ui| distance(ui, d, &["satin", "distance"], &tr("Distance:"), unit));
                        });
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Size:"), |ui| distance(ui, d, &["satin", "size"], &tr("Size:"), unit));
                            flag(ui, d, &["satin", "invert"], &tr("Invert"));
                        });
                    });
                }
                "feather" => section(ui, tr("Options"), |ui| {
                    field(ui, &tr("Feather Width:"), |ui| distance(ui, d, &["feather"], &tr("Feather Width:"), unit));
                    field(ui, &tr("Choke:"), |ui| percent(ui, d, &["featherOptions", "choke"], &tr("Choke:"), 0.0..=100.0));
                    field(ui, &tr("Corners:"), |ui| {
                        let options = [(json!("sharp"), "Sharp"), (json!("rounded"), "Rounded"), (json!("diffused"), "Diffused")];
                        option(ui, d, &["featherOptions", "corners"], &tr("Corners:"), &options, json!("diffused"), &tr);
                    });
                }),
                "directionalFeather" => section(ui, tr("Feather Widths"), |ui| {
                    for (row, sides) in [[(0, "Top:"), (1, "Left:")], [(2, "Bottom:"), (3, "Right:")]].into_iter().enumerate() {
                        Row::new().id_salt(("fx_widths", row)).show(ui, |ui, _| {
                            for (i, l) in sides {
                                field(ui, &tr(l), |ui| {
                                    let mut widths: Vec<f64> =
                                        (0..4).map(|k| fx(d, &["directionalFeather", "widths"])[k].as_f64().unwrap_or(0.0)).collect();
                                    if let Some(v) = measure(ui, ("fx_width", i), &tr(l), widths[i], unit, Some((0.0, 10_000.0))) {
                                        widths[i] = v;
                                        set(d, &["directionalFeather", "widths"], json!(widths));
                                    }
                                });
                            }
                        });
                    }
                }),
                "gradientFeather" => {
                    section(ui, tr("Gradient Stops"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Start Opacity:"), |ui| percent_of_one(ui, d, &["gradientFeather", "start"], &tr("Start Opacity:")));
                            field(ui, &tr("End Opacity:"), |ui| percent_of_one(ui, d, &["gradientFeather", "end"], &tr("End Opacity:")));
                        });
                    });
                    section(ui, tr("Options"), |ui| {
                        Row::new().show(ui, |ui, _| {
                            field(ui, &tr("Type:"), |ui| {
                                let options = [(json!(false), "Linear"), (json!(true), "Radial")];
                                option(ui, d, &["gradientFeather", "radial"], &tr("Type:"), &options, json!(false), &tr);
                            });
                            field(ui, &tr("Angle:"), |ui| angle(ui, d, &["gradientFeather", "angle"], &tr("Angle:"), true, global));
                        });
                    });
                }
                _ => {}
            }
        });
    }

    /// The Effects dialog's form: Settings for, the effect list (a box turns an effect on, choosing its name shows its
    /// settings and turns it on), the summary, the settings of the effect shown and Preview.
    pub(crate) fn show(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let shown = d.fields.get("page").and_then(Value::as_str).unwrap_or("transparency").to_owned();
        let view: &DesignApp = app;
        let group = d.fields.get("group").and_then(Value::as_bool).unwrap_or(false);
        let current = d.fields.get("level").and_then(Value::as_str).unwrap_or("object").to_owned();
        let levels: Vec<(String, String)> = match d.fields.get("levels").and_then(Value::as_object) {
            Some(drafted) => designcraft_doc::Level::ALL
                .into_iter()
                .filter(|l| drafted.contains_key(l.id()) || l.id() == current)
                .map(|l| (l.id().to_owned(), tr(level_label(l, group))))
                .collect(),
            None => vec![(current.clone(), tr(level_label(designcraft_doc::Level::Object, group)))],
        };
        Stack::new().id_salt("effects_form").fill_width().show(ui, |ui, _| {
            field(ui, &tr("Settings for:"), |ui| {
                if let Some(to) = level(ui, "fx_level", &tr("Settings for:"), &levels, &current, levels.len() > 1) {
                    show_level(d, &to);
                }
            });
            Row::new().id_salt("effects_columns").show(ui, |ui, _| {
                Stack::new().id_salt("effects_list").show(ui, |ui, _| {
                    let fx = d.fields.get("fx").cloned().unwrap_or(Value::Null);
                    let rows = Rows(
                        PAGES.iter().map(|(key, label)| ((*key).to_owned(), tr(label), (*key != "transparency").then(|| is_on(&fx, key)))).collect(),
                    );
                    let picked = effect_list(ui, tr("Effects"), &rows, &shown);
                    if let Some(f) = d.fields.get_mut("fx") {
                        for (key, on) in &picked.switched {
                            switch(f, key, *on);
                        }
                    }
                    for (key, _) in &picked.switched {
                        mark_switched(d, key);
                    }
                    if let Some(page) = picked.page.filter(|page| *page != shown) {
                        d.fields.insert("page".into(), json!(page));
                        // Choosing an effect turns it on, unless its own box was just turned off in the same pass.
                        if !picked.switched.iter().any(|(key, _)| *key == page)
                            && let Some(f) = d.fields.get_mut("fx")
                        {
                            turn_on(f, &page);
                            mark_switched(d, &page);
                        }
                    }
                    Text::new(summary(&lang, d)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
                // The settings of each level are fields of their own: a value typed and not yet committed is dropped when
                // another level is shown, never committed into that level.
                let level = d.fields.get("level").and_then(Value::as_str).unwrap_or("object").to_owned();
                Stack::new().id_salt(("effects_settings", level.clone())).fill_width().show(ui, |ui, _| {
                    page(view, ui, d, &shown);
                    // Feathers on the Stroke and Text levels fade from the frame's edge, not the stroke's or the glyphs'.
                    if FEATHER_PAGES.contains(&shown.as_str()) && matches!(level.as_str(), "stroke" | "text") {
                        Text::new(tr(FEATHER_NOTE)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    }
                });
            });
            if let Some(on) = check(ui, "fx_preview", &tr("Preview"), d.fields.get("preview").and_then(Value::as_bool).unwrap_or(false)) {
                d.fields.insert("preview".into(), json!(on));
            }
            if let Some(status) = d.fields.get("status").and_then(Value::as_str) {
                Text::new(tr(status)).shade(Shade::Muted).show(ui);
            }
        });
        // The page shows the draft while Preview is on: once per shown pass, never from a measuring one.
        if !ui.is_sizing_pass() && !craft_ui_widgets::runtime::measure::active(ui.ctx()) {
            preview(app, d);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_an_empty_path_changes_nothing() {
        let mut d = Dialog::new(ID, json!({"fx": {"dropShadow": {"distance": 7.0}}}));
        set(&mut d, &[], json!(1));
        assert_eq!(d.fields.get("fx"), Some(&json!({"dropShadow": {"distance": 7.0}})));
        set(&mut d, &["dropShadow", "size"], json!(3.0));
        assert_eq!(num(&d, &["dropShadow", "size"]), 3.0);
    }

    /// Across a selection whose first object already has an effect on, turning that effect on in the
    /// dialog still sends it as on, so the other objects get it.
    #[test]
    fn turning_on_an_effect_the_first_object_has_is_still_sent() {
        let fill = json!({"opacity": 1.0, "blend": "Normal", "fx": {"dropShadow": {"on": true, "distance": 7.0}}});
        let mut d = Dialog::new(ID, json!({"ids": [1, 2], "level": "fill", "levels": {}, "opacity": 1.0, "blend": "Normal", "fx": fill["fx"]}));
        d.fields.insert(OPENED.into(), json!({ "fill": fill }));
        assert!(!changes(&params(&d)), "an untouched draft changes nothing");
        mark_switched(&mut d, "dropShadow");
        assert_eq!(params(&d)["levels"]["fill"]["effects"], json!({"dropShadow": {"on": true}}));
    }

    /// Opened with no page, the dialog shows the first object's first effect; leaving it untouched
    /// sends nothing, so the other objects don't get that effect.
    #[test]
    fn the_page_shown_by_default_is_not_sent_as_turned_on() {
        let (mut app, a) = app_with_frame();
        let b = app.run("frame.create", json!({"rect": [400, 100, 500, 200]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.dropShadow", json!({"ids": [a], "on": true})).unwrap();
        app.run("selection.set", json!({"ids": [a, b]})).unwrap();
        open_at(&mut app, None, Level::Object).unwrap();
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.fields["page"], json!("dropShadow"), "the dialog shows the first object's shadow");
        assert!(!changes(&params(d)), "an untouched draft changes nothing: {}", params(d));
    }

    fn app_with_frame() -> (DesignApp, u64) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "inches", "verticalUnits": "inches"})).unwrap();
        let id = app.run("frame.create", json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.fill", json!({"swatch": "[Paper]"})).unwrap();
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        (app, id)
    }

    #[test]
    fn set_makes_the_path_and_ignores_an_empty_one() {
        let mut d = Dialog::new(ID, json!({"fx": {}}));
        set(&mut d, &["featherOptions", "choke"], json!(20));
        assert_eq!(d.fields["fx"]["featherOptions"]["choke"], json!(20));
        let before = d.fields.clone();
        set(&mut d, &[], json!(1));
        assert_eq!(d.fields, before, "an empty path changes nothing (and doesn't panic)");
    }

    /// Across a selection the dialog opens on the first object's values: a level sends only what
    /// was edited on it, so the other objects keep their own opacity and effect settings.
    #[test]
    fn a_level_sends_only_the_settings_edited_on_it() {
        let fill = json!({"opacity": 0.4, "blend": "Normal", "fx": {"dropShadow": {"on": false, "distance": 7.0}}});
        let mut d = Dialog::new(ID, json!({"ids": [1, 2], "level": "fill", "levels": {}, "opacity": 0.4, "blend": "Normal", "fx": fill["fx"]}));
        d.fields.insert(OPENED.into(), json!({ "fill": fill }));
        d.fields.insert("blend".into(), json!("Multiply"));
        set(&mut d, &["dropShadow", "on"], json!(true));
        let sent = &params(&d)["levels"]["fill"];
        assert_eq!(sent["blend"], "Multiply", "{sent}");
        assert_eq!(sent["effects"], json!({"dropShadow": {"on": true}}), "{sent}");
        assert!(sent.get("opacity").is_none(), "{sent}");
    }

    /// Across a selection at 100 % and 50 %, Opacity edited away and back to the first object's 100 %
    /// is still sent, so the second object gets it too; so is an effect turned on and off again that
    /// the first object has off.
    #[test]
    fn a_setting_edited_back_to_the_first_objects_value_is_still_sent() {
        let (mut app, a) = app_with_frame();
        let b = app.run("frame.create", json!({"rect": [400, 100, 500, 200]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.opacity", json!({"ids": [b], "level": "fill", "opacity": 0.5})).unwrap();
        app.run("selection.set", json!({"ids": [a, b]})).unwrap();
        open_at(&mut app, Some("transparency"), Level::Fill).unwrap();
        let d = app.ui.dialog.as_mut().unwrap();
        assert_eq!(d.fields["level"], json!("fill"));
        assert_eq!(d.fields["opacity"].as_f64(), Some(1.0), "the dialog shows the first object's opacity");
        assert!(!changes(&params(d)), "an untouched draft changes nothing");
        for o in [0.5, 1.0] {
            d.fields.insert("opacity".into(), json!(o));
            mark_edited(d, &["opacity"]);
        }
        for on in [true, false] {
            set(d, &["dropShadow", "on"], json!(on));
        }
        let sent = &params(d)["levels"]["fill"];
        assert_eq!(sent["opacity"].as_f64(), Some(1.0), "{sent}");
        assert_eq!(sent["effects"], json!({"dropShadow": {"on": false}}), "{sent}");
        assert!(sent.get("blend").is_none(), "{sent}");
        let d = d.clone();
        confirm(&mut app, &d).unwrap();
        let opacity = |app: &DesignApp, id: u64| {
            app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().transparency(Level::Fill).unwrap().opacity
        };
        assert!(opacity(&app, b) > 0.99, "OK sets the second object's fill level to 100 %");
    }

    #[test]
    fn offsets_follow_distance_and_angle_as_in_indesign() {
        let (mut app, _) = app_with_frame();
        open(&mut app, "dropShadow").unwrap();
        let d = app.ui.dialog.as_mut().unwrap();
        set(d, &["dropShadow", "distance"], json!(7.0));
        set(d, &["dropShadow", "angle"], json!(120.0));
        // InDesign shows 7 pt at 120° as X 0.0486 in, Y 0.0842 in.
        let a = 120f64.to_radians();
        assert!(((-7.0 * a.cos()) / 72.0 - 0.0486).abs() < 1e-4 && ((7.0 * a.sin()) / 72.0 - 0.0842).abs() < 1e-4);
        let p = params(d);
        assert_eq!(p["levels"]["object"]["effects"]["dropShadow"]["on"], true, "chosen from the menu: on");
        assert_eq!(summary("en", d), "OBJECT: Normal 100%; Drop Shadow");
    }

    /// The Effects dialog under the framework's dialog host, driven with real pointer and key events: its
    /// controls edit the draft only, Preview shows it on the page, OK applies it as one undo step and Cancel
    /// takes the preview away.
    mod framework_form {
        use super::*;
        use egui::accesskit::{Role, TreeUpdate};
        use egui::{Event, Key, Modifiers, PointerButton};

        struct Window {
            app: DesignApp,
            ctx: egui::Context,
            ax: Option<TreeUpdate>,
            time: f64,
        }

        impl Window {
            fn new(mut app: DesignApp) -> Self {
                app.ui.language = "en".into();
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                app.install_framework(&ctx);
                app.raw_input_hook(&ctx, &mut egui::RawInput::default());
                let out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1100.0))),
                        max_texture_side: Some(8192),
                        ..Default::default()
                    },
                    |ui| {
                        crate::theme::install_fonts(ui.ctx(), "");
                    },
                );
                out.drop_without_applying_deltas();
                let mut w = Window { app, ctx, ax: None, time: 1.0 };
                w.idle();
                w
            }

            fn frame(&mut self, events: Vec<Event>) {
                self.time += 0.05;
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1100.0))),
                    max_texture_side: Some(8192),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                };
                self.app.raw_input_hook(&self.ctx, &mut input);
                let ctx = self.ctx.clone();
                let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(&mut self.app, ui.ctx()));
                self.ax = out.platform_output.accesskit_update.take();
                out.drop_without_applying_deltas();
            }

            fn idle(&mut self) {
                for _ in 0..8 {
                    self.frame(Vec::new());
                }
            }

            fn key_with(&mut self, key: Key, modifiers: Modifiers) {
                for pressed in [true, false] {
                    self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
                }
                self.frame(Vec::new());
            }

            /// The one accessibility node of `role` named `name`, and its bounds.
            fn control(&self, role: Role, name: &str) -> egui::Rect {
                let matches: Vec<_> = self.ax.as_ref().unwrap().nodes.iter().filter(|(_, n)| n.role() == role && n.label() == Some(name)).collect();
                assert_eq!(matches.len(), 1, "exactly one {role:?} named {name}");
                let b = matches[0].1.bounds().unwrap();
                egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))
            }

            fn click(&mut self, role: Role, name: &str) {
                let at = self.control(role, name).center();
                self.frame(vec![Event::PointerMoved(at)]);
                for pressed in [true, false] {
                    self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
                }
                self.idle();
            }

            /// Whether the effect list's row named `name` is selected.
            fn selected(&self, name: &str) -> bool {
                let ax = self.ax.as_ref().unwrap();
                ax.nodes.iter().any(|(_, n)| n.role() == Role::ListItem && n.label() == Some(name) && n.is_selected() == Some(true))
            }

            fn draft(&self, path: &[&str]) -> Value {
                let mut v = self.app.ui.dialog.as_ref().unwrap().fields.get("fx").cloned().unwrap_or(Value::Null);
                for k in path {
                    v = v[*k].clone();
                }
                v
            }
        }

        fn undo(app: &DesignApp) -> usize {
            app.session.doc().unwrap().history.undo.len()
        }

        fn effects(app: &DesignApp, id: u64) -> designcraft_doc::Effects {
            app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().effects.clone()
        }

        fn window() -> (Window, u64) {
            let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({})).unwrap();
            app.run("document.preferences", json!({"horizontalUnits": "inches", "verticalUnits": "inches"})).unwrap();
            let id = app.run("frame.create", json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
            app.run("object.fill", json!({"swatch": "[Paper]"})).unwrap();
            app.run("selection.set", json!({"ids": [id]})).unwrap();
            (Window::new(app), id)
        }

        #[test]
        fn the_framework_form_edits_the_draft_previews_and_applies_once() {
            let (mut w, id) = window();
            let u0 = undo(&w.app);
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            w.idle();
            for (role, name) in [
                (Role::ComboBox, "Mode:"),
                (Role::ComboBox, "Color:"),
                (Role::TextInput, "Distance:"),
                (Role::CheckBox, "Use Global Light"),
                // The effects are the list's rows (each with its on box), no longer radio buttons.
                (Role::ListItem, "Drop Shadow"),
                (Role::CheckBox, "Drop Shadow"),
                (Role::CheckBox, "Preview"),
                (Role::Button, "OK"),
                (Role::Button, "Cancel"),
            ] {
                w.control(role, name);
            }
            // Preview: the shadow is on the page while the dialog is open, without an undo step.
            assert!(effects(&w.app, id).drop_shadow.on);
            assert_eq!(undo(&w.app), u0);

            // A typed size, in any unit, goes into the draft in points once the field is left.
            w.click(Role::TextInput, "Size:");
            w.key_with(Key::A, Modifiers::COMMAND);
            w.frame(vec![Event::Text("9 pt".into())]);
            w.key_with(Key::Tab, Modifiers::NONE);
            w.idle();
            assert_eq!(w.draft(&["dropShadow", "size"]), json!(9.0));
            let global = w.draft(&["dropShadow", "globalLight"]).as_bool().unwrap_or(false);
            w.click(Role::CheckBox, "Use Global Light");
            assert_eq!(w.draft(&["dropShadow", "globalLight"]), json!(!global));
            assert_eq!(undo(&w.app), u0, "the controls edit the draft and the preview only");
            assert_eq!(effects(&w.app, id).drop_shadow.size, 9.0, "the preview follows the draft");

            // OK: the draft is applied once, as one undo step.
            w.click(Role::Button, "OK");
            assert!(w.app.ui.dialog.is_none());
            let applied = effects(&w.app, id);
            assert!(applied.drop_shadow.on && applied.drop_shadow.size == 9.0 && applied.drop_shadow.global_light == !global);
            assert_eq!(undo(&w.app), u0 + 1, "one undo step");
            w.app.run("edit.undo", json!({})).unwrap();
            assert!(!effects(&w.app, id).drop_shadow.on);

            // Cancel: the preview goes and nothing is applied.
            crate::menus::activate(&mut w.app, "object.innerShadow", &Value::Null);
            w.idle();
            assert!(effects(&w.app, id).inner_shadow.on);
            w.click(Role::Button, "Cancel");
            assert!(w.app.ui.dialog.is_none());
            assert!(!effects(&w.app, id).inner_shadow.on);
            assert_eq!(undo(&w.app), u0);
        }

        /// While a tool's drag is open Effects does not open, no preview starts, and the reason is
        /// returned.
        #[test]
        fn the_dialog_does_not_open_while_a_tool_drag_is_open() {
            use designcraft_tools::{PointerEvent, PointerKind};
            let (mut w, id) = window();
            let v = designcraft_engine::ViewInfo::at_zoom(1.0);
            w.app.session.set_tool("rectangle");
            w.app.session.pointer(&PointerEvent::new(PointerKind::Down, 400.0, 400.0), v).unwrap();
            w.app.session.pointer(&PointerEvent::new(PointerKind::Drag, 450.0, 450.0), v).unwrap();
            let label = w.app.session.doc().unwrap().interaction.as_ref().map(|it| it.label.clone()).expect("the drag is open");
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            w.idle();
            assert!(w.app.ui.dialog.is_none(), "the dialog does not open");
            assert_eq!(open(&mut w.app, "dropShadow"), Err(FINISH_INTERACTION.to_string()));
            assert_eq!(w.app.session.doc().unwrap().interaction.as_ref().map(|it| it.label.clone()), Some(label), "the drag stays open");
            assert!(!effects(&w.app, id).drop_shadow.on);
        }

        /// Choosing an effect's name in the list shows its page and turns it on; its box turns it off again,
        /// in the draft alone.
        #[test]
        fn the_effect_list_shows_a_page_and_its_box_turns_the_effect_off() {
            let (mut w, _) = window();
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            w.idle();
            let u0 = undo(&w.app);
            assert!(w.selected("Drop Shadow"), "the effect the dialog opened on is the selected row");
            // The effects are the list's rows, no longer radio buttons: a click on a name shows its page.
            w.click(Role::ListItem, "Outer Glow");
            assert_eq!(w.app.ui.dialog.as_ref().unwrap().s("page"), "outerGlow");
            assert!(w.selected("Outer Glow") && !w.selected("Drop Shadow"), "the shown effect is the one selected row");
            assert_eq!(w.draft(&["outerGlow", "on"]), json!(true));
            w.control(Role::ComboBox, "Mode:");
            w.click(Role::CheckBox, "Outer Glow");
            assert_eq!(w.draft(&["outerGlow", "on"]), json!(false));
            assert_eq!(w.draft(&["dropShadow", "on"]), json!(true), "the other effects stay as they were");
            assert_eq!(undo(&w.app), u0);
            w.click(Role::Button, "Cancel");
            assert!(w.app.ui.dialog.is_none());
        }

        /// The status line of the open dialog, if it has one.
        fn status(w: &Window) -> Option<Value> {
            w.app.ui.dialog.as_ref().and_then(|d| d.fields.get("status")).cloned()
        }

        /// Sets the draft's Preview box as a click on it would.
        fn set_preview(w: &mut Window, on: bool) {
            if let Some(d) = w.app.ui.dialog.as_mut() {
                d.fields.insert("preview".into(), json!(on));
            }
        }

        /// Undo while the preview is shown acts on the document without the preview. The dialog's ids
        /// may then name other objects, so Preview and OK do nothing with the reason on the status
        /// line, and Cancel leaves the undone document as it is.
        #[test]
        fn undo_ends_the_effects_preview_and_cancel_keeps_the_undo() {
            let (mut w, id) = window();
            let item = |app: &DesignApp| app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
            let filled = item(&w.app).fill.clone();
            crate::menus::activate(&mut w.app, "object.innerShadow", &Value::Null);
            w.idle();
            assert!(item(&w.app).effects.inner_shadow.on, "previewed");
            // Undo takes back the fill, not the preview.
            w.app.run("edit.undo", json!({})).unwrap();
            assert_ne!(item(&w.app).fill, filled, "the fill is undone");
            w.idle();
            assert!(!item(&w.app).effects.inner_shadow.on, "no preview on the changed document");
            assert!(w.app.session.active().unwrap().interaction.is_none());
            assert_eq!(status(&w), Some(json!(DOCUMENT_CHANGED)));
            assert_eq!(crate::dialogs::confirm(&mut w.app), Err(DOCUMENT_CHANGED.to_string()));
            assert!(!item(&w.app).effects.inner_shadow.on, "OK applies nothing");
            crate::dialogs::cancel(&mut w.app);
            assert!(w.app.session.active().unwrap().interaction.is_none());
            let it = item(&w.app);
            assert!(!it.effects.inner_shadow.on, "Cancel takes the preview away");
            assert_ne!(it.fill, filled, "Cancel keeps the Undo");
            // Redo brings the fill back once, with no preview in it.
            w.app.run("edit.redo", json!({})).unwrap();
            let it = item(&w.app);
            assert_eq!(it.fill, filled);
            assert!(!it.effects.inner_shadow.on, "the redone document holds no preview");
        }

        /// A gesture that replaced the preview stays open: the preview is not written into it, OK
        /// waits for it with the reason on the status line, and Cancel leaves it open.
        #[test]
        fn a_gesture_that_replaced_the_effects_preview_stays() {
            let (mut w, id) = window();
            let size = |app: &DesignApp| effects(app, id).inner_shadow.size;
            crate::menus::activate(&mut w.app, "object.innerShadow", &Value::Null);
            w.idle();
            assert!(w.app.session.active().unwrap().interaction.is_some(), "previewed");
            let previewed = size(&w.app);
            assert_ne!(previewed, 9.0);
            // An open interaction refuses another, so the preview's ends before the gesture begins.
            w.app.session.cancel_interaction();
            w.app.session.begin_interaction("Move").unwrap();
            let previewed = size(&w.app);
            let moving = w.app.session.active().unwrap().interaction.as_ref().unwrap().id;
            if let Some(d) = w.app.ui.dialog.as_mut() {
                set(d, &["innerShadow", "size"], json!(9.0));
            }
            w.idle();
            assert_eq!(w.app.session.active().unwrap().interaction.as_ref().map(|it| it.id), Some(moving), "the gesture stays open");
            assert_eq!(size(&w.app), previewed, "the new size is not written into the gesture");
            assert!(crate::dialogs::confirm(&mut w.app).is_err(), "OK waits for the gesture");
            assert_eq!(w.app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(ID), "the dialog stays open");
            assert_eq!(w.app.session.active().unwrap().interaction.as_ref().map(|it| it.id), Some(moving));
            crate::dialogs::cancel(&mut w.app);
            assert_eq!(w.app.session.active().unwrap().interaction.as_ref().map(|it| it.id), Some(moving), "Cancel leaves the gesture open");
        }

        /// A second document with a frame of the same id as the first document's frame.
        fn second_document(app: &mut DesignApp, id: u64) {
            app.run("file.new", json!({})).unwrap();
            let other = app.run("frame.create", json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
            assert_eq!(other, id, "the second document's frame has the same id");
        }

        /// OK while another document is active applies nothing there (the dialog's ids are its own
        /// document's objects): the dialog stays open with the reason, and Preview turned on there
        /// shows nothing. Back in its document, OK applies the effects as one undo step.
        #[test]
        fn ok_in_another_document_does_not_apply_the_effects_there() {
            let (mut w, id) = window();
            let shadow =
                |app: &DesignApp, doc: usize| app.session.documents()[doc].doc.item(designcraft_doc::ItemId(id)).unwrap().effects.drop_shadow.on;
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            set_preview(&mut w, false);
            w.idle();
            second_document(&mut w.app, id);
            let second = w.app.session.active().unwrap().doc.clone();
            w.idle();
            assert_eq!(status(&w), Some(json!(OTHER_DOCUMENT)), "the reason shows with Preview off");
            // Preview on with the second document active.
            set_preview(&mut w, true);
            w.idle();
            assert!(w.app.session.active().unwrap().interaction.is_none(), "no preview in the second document");
            assert_eq!(w.app.session.active().unwrap().doc, second);
            assert_eq!(status(&w), Some(json!(OTHER_DOCUMENT)));
            assert_eq!(crate::dialogs::confirm(&mut w.app), Err(OTHER_DOCUMENT.to_string()));
            assert_eq!(w.app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(ID), "the dialog stays open");
            assert_eq!(w.app.session.active().unwrap().doc, second, "nothing changes in the second document");
            assert!(!shadow(&w.app, 0));
            // Back in the first document: the preview shows, the reason goes, and OK applies there.
            w.app.session.set_active(0);
            w.idle();
            assert!(shadow(&w.app, 0), "previewed");
            assert_eq!(status(&w), None);
            let undo = w.app.session.active().unwrap().history.undo.len();
            crate::dialogs::confirm(&mut w.app).unwrap();
            assert!(shadow(&w.app, 0));
            assert_eq!(w.app.session.active().unwrap().history.undo.len(), undo + 1, "one undo step");
            assert!(!shadow(&w.app, 1));
            assert_eq!(w.app.session.documents()[1].doc, second);
        }

        /// With the preview shown in its document, OK in another document applies nothing there and
        /// leaves the preview; once the dialog's document is closed, OK and Preview do nothing.
        #[test]
        fn the_effects_preview_and_ok_stay_with_the_dialogs_document() {
            let (mut w, id) = window();
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            w.idle();
            let previewed = w.app.session.active().unwrap().doc.clone();
            second_document(&mut w.app, id);
            let second = w.app.session.active().unwrap().doc.clone();
            if let Some(d) = w.app.ui.dialog.as_mut() {
                set(d, &["dropShadow", "size"], json!(9.0));
            }
            w.idle();
            assert!(crate::dialogs::confirm(&mut w.app).is_err());
            assert_eq!(w.app.session.active().unwrap().doc, second, "nothing changes in the second document");
            assert!(w.app.session.active().unwrap().interaction.is_none());
            assert_eq!(w.app.session.documents()[0].doc, previewed, "the preview stays in its document");
            // The dialog's document closes: nothing is previewed or applied in the open one.
            w.app.session.close_document(0);
            // The first preview update after the close shows the reason.
            let mut d = w.app.ui.dialog.take().unwrap();
            preview(&mut w.app, &mut d);
            assert_eq!(d.fields.get("status"), Some(&json!(DOCUMENT_CLOSED)), "the reason shows at once");
            w.app.ui.dialog = Some(d);
            w.idle();
            assert!(w.app.session.active().unwrap().interaction.is_none(), "no preview in the open document");
            assert_eq!(status(&w), Some(json!(DOCUMENT_CLOSED)), "the reason shows before OK");
            assert_eq!(crate::dialogs::confirm(&mut w.app), Err(DOCUMENT_CLOSED.to_string()));
            assert_eq!(w.app.session.active().unwrap().doc, second);
            crate::dialogs::cancel(&mut w.app);
            assert!(w.app.ui.dialog.is_none());
            assert_eq!(w.app.session.active().unwrap().doc, second);
        }

        /// A number typed while another document is active is read in the unit of the dialog's
        /// document (inches), not in the active document's (points).
        #[test]
        fn typed_values_use_the_dialogs_document_unit() {
            let (mut w, id) = window();
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            set_preview(&mut w, false);
            w.idle();
            second_document(&mut w.app, id);
            w.idle();
            w.click(Role::TextInput, "Size:");
            w.key_with(Key::A, Modifiers::COMMAND);
            w.frame(vec![Event::Text("1".into())]);
            w.key_with(Key::Tab, Modifiers::NONE);
            w.idle();
            assert_eq!(w.draft(&["dropShadow", "size"]), json!(72.0), "1 in");
        }

        /// Effects does not open while a gesture is open: once the gesture is canceled, nothing
        /// from it can be applied by the dialog.
        #[test]
        fn effects_does_not_open_during_a_gesture() {
            let (mut w, id) = window();
            w.app.session.begin_interaction("Move").unwrap();
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            assert!(w.app.ui.dialog.is_none(), "the dialog does not open");
            assert_eq!(open(&mut w.app, "dropShadow"), Err(FINISH_INTERACTION.to_string()), "a script is told why");
            w.app.session.cancel_interaction();
            assert!(!effects(&w.app, id).drop_shadow.on);
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            assert_eq!(w.app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(ID), "it opens once the gesture ends");
        }

        /// Opens the dialog with Preview off on a new frame made after `window`'s, and returns that
        /// frame's id.
        fn dialog_on_a_new_frame(w: &mut Window) -> u64 {
            let id = w.app.run("frame.create", json!({"rect": [320, 320, 400, 400]})).unwrap()["id"].as_u64().unwrap();
            w.app.run("selection.set", json!({"ids": [id]})).unwrap();
            crate::menus::activate(&mut w.app, "object.dropShadow", &Value::Null);
            set_preview(w, false);
            w.idle();
            id
        }

        /// After Undo takes the dialog's frame away, a new frame gets an id of its own: OK and
        /// Preview leave the new frame alone and the status line says why.
        #[test]
        fn after_undo_a_new_frame_is_left_alone() {
            let (mut w, _) = window();
            let id = dialog_on_a_new_frame(&mut w);
            w.app.run("edit.undo", json!({})).unwrap();
            let new = w.app.run("frame.create", json!({"rect": [20, 20, 60, 60]})).unwrap()["id"].as_u64().unwrap();
            assert_ne!(new, id, "the new frame doesn't take the undone frame's id");
            let doc = w.app.session.active().unwrap().doc.clone();
            set_preview(&mut w, true);
            w.idle();
            assert!(w.app.session.active().unwrap().interaction.is_none(), "no preview");
            assert_eq!(status(&w), Some(json!(DOCUMENT_CHANGED)));
            assert_eq!(crate::dialogs::confirm(&mut w.app), Err(DOCUMENT_CHANGED.to_string()));
            assert_eq!(w.app.session.active().unwrap().doc, doc, "the new frame keeps no shadow");
        }

        /// A selection change while the dialog is open leaves its objects as they were: OK still
        /// applies the effects to them.
        #[test]
        fn a_selection_change_leaves_the_dialog_working() {
            let (mut w, first) = window();
            let id = dialog_on_a_new_frame(&mut w);
            w.app.run("selection.set", json!({"ids": [first]})).unwrap();
            w.idle();
            assert_eq!(status(&w), None);
            crate::dialogs::confirm(&mut w.app).unwrap();
            let doc = &w.app.session.active().unwrap().doc;
            assert!(doc.item(designcraft_doc::ItemId(id)).unwrap().effects.drop_shadow.on);
            assert!(!doc.item(designcraft_doc::ItemId(first)).unwrap().effects.drop_shadow.on);
        }

        /// A change to the dialog's object stops Preview and OK with the reason on the status line;
        /// once Undo puts the object back as it was, the reason goes and OK applies the effects.
        #[test]
        fn the_changed_reason_goes_when_undo_puts_the_object_back() {
            let (mut w, _) = window();
            let id = dialog_on_a_new_frame(&mut w);
            // The selection is still the dialog's frame.
            w.app.run("object.fill", json!({"swatch": "[Black]"})).unwrap();
            w.idle();
            assert_eq!(status(&w), Some(json!(DOCUMENT_CHANGED)));
            w.app.run("edit.undo", json!({})).unwrap();
            w.idle();
            assert_eq!(status(&w), None, "the reason goes");
            crate::dialogs::confirm(&mut w.app).unwrap();
            assert!(effects(&w.app, id).drop_shadow.on);
        }

        /// File › Revert keeps the document's uid but replaces it: a frame made after Revert gets an
        /// id of its own, and OK leaves the reverted document alone.
        #[cfg(not(target_arch = "wasm32"))]
        #[test]
        fn after_revert_ok_leaves_the_reverted_document_alone() {
            let (mut w, _) = window();
            let dir = tempfile::tempdir().unwrap();
            w.app.run("file.saveAs", json!({"path": dir.path().join("revert.designcraft")})).unwrap();
            let uid = w.app.session.active().unwrap().uid;
            let id = dialog_on_a_new_frame(&mut w);
            w.app.run("file.revert", json!({})).unwrap();
            assert_eq!(w.app.session.active().unwrap().uid, uid, "Revert keeps the uid");
            let new = w.app.run("frame.create", json!({"rect": [20, 20, 60, 60]})).unwrap()["id"].as_u64().unwrap();
            assert_ne!(new, id, "the new frame doesn't take the dialog's id");
            let doc = w.app.session.active().unwrap().doc.clone();
            w.idle();
            assert_eq!(status(&w), Some(json!(DOCUMENT_CHANGED)));
            assert_eq!(crate::dialogs::confirm(&mut w.app), Err(DOCUMENT_CHANGED.to_string()));
            assert_eq!(w.app.session.active().unwrap().doc, doc, "nothing changes in the reverted document");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
