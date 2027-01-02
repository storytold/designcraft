//! Find/Change › Glyph: a character set in a given font family and style to find, and the character, family and style
//! Change puts in its place. Each group is a dialog field holding `{family, style, char, gid, by}`; `by` is `gid` when
//! the glyph is named by its glyph ID, and the request ([`request`]) names it by that ID or by its character.

use super::Dialog;
use super::find_forms::{find_change_status, picker, scope_field};
use super::frame_forms::{field, message};
use crate::DesignApp;
use craft_ui_widgets::buttons::{Button, IconButton};
use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::form::{Field, FieldGroup, Help};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::popover::Popover;
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::text::TextField;
use egui::Ui;
use serde_json::{Map, Value, json};

/// The dialog field of the Find Glyph group.
pub(super) const FIND: &str = "glyph";
/// The dialog field of the Change Glyph group.
pub(super) const CHANGE: &str = "changeGlyph";

/// How tall the glyph chooser's grid grows before it scrolls.
const CHOOSER_HEIGHT: f32 = 240.0;

/// The engine's `glyph` or `changeGlyph` for a group's field `v`: its family and style, and its glyph by ID when `by` is
/// `gid`, else by character. A part left empty goes as it is, so the engine says what is missing.
pub(super) fn request(v: Option<&Value>) -> Value {
    let get = |k: &str| v.and_then(|g| g.get(k)).cloned().unwrap_or(json!(""));
    let mut g = json!({"family": get("family"), "style": get("style")});
    if by_gid(v) {
        g["gid"] = v.and_then(|g| g.get("gid")).cloned().unwrap_or(Value::Null);
    } else {
        g["char"] = get("char");
    }
    g
}

/// Whether a group names a glyph the engine can look for: a family, a style, and one character or a glyph ID.
pub(super) fn complete(v: Option<&Value>) -> bool {
    let text = |k: &str| v.and_then(|g| g.get(k)).and_then(Value::as_str).unwrap_or("");
    let named = if by_gid(v) { v.and_then(|g| g.get("gid")).and_then(Value::as_u64).is_some() } else { text("char").chars().count() == 1 };
    !text("family").is_empty() && !text("style").is_empty() && named
}

fn by_gid(v: Option<&Value>) -> bool {
    v.and_then(|g| g.get("by")).and_then(Value::as_str) == Some("gid")
}

/// A group's field `k` as text.
fn get(d: &Dialog, key: &str, k: &str) -> String {
    d.fields.get(key).and_then(|g| g.get(k)).and_then(Value::as_str).unwrap_or("").to_owned()
}

/// Sets a group's field `k`.
fn set(d: &mut Dialog, key: &str, k: &str, value: Value) {
    let mut group = d.fields.get(key).and_then(Value::as_object).cloned().unwrap_or_else(Map::new);
    group.insert(k.into(), value);
    d.fields.insert(key.into(), Value::Object(group));
}

/// The character typed in a Glyph field: the one character it holds, or the one its Unicode value names (`U+20AC`).
fn typed_glyph(text: &str) -> Option<char> {
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(c);
    }
    let t = text.trim();
    let hex = t.strip_prefix("U+").or_else(|| t.strip_prefix("u+"))?;
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

/// The font families and styles the active document's text is set in (`font.list` entries with characters), read again
/// only when the document changes.
fn document_fonts(app: &mut DesignApp, ui: &Ui) -> Vec<(String, String)> {
    let Some(key) = app.session.active().map(|st| (st.uid, st.revision)) else { return Vec::new() };
    let id = egui::Id::unique(("find_glyph_fonts", key));
    if let Some(fonts) = ui.data(|d| d.get_temp::<Vec<(String, String)>>(id)) {
        return fonts;
    }
    let list = app.session.execute("font.list", &json!({})).unwrap_or(Value::Null);
    let fonts: Vec<(String, String)> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["characters"].as_u64().is_some_and(|n| n > 0))
        .filter_map(|f| Some((f["family"].as_str()?.to_owned(), f["style"].as_str()?.to_owned())))
        .collect();
    ui.data_mut(|d| d.insert_temp(id, fonts.clone()));
    fonts
}

/// The families a group offers, and each family's styles.
struct FontChoices {
    families: Vec<(String, String)>,
    /// The document's own (family, style) pairs: a Find group offers these styles before the installed ones.
    used: Vec<(String, String)>,
    find: bool,
}

impl FontChoices {
    fn styles(&self, db: &designcraft_fonts::ScopedFonts<'_>, family: &str) -> Vec<(String, String)> {
        let mut styles: Vec<String> =
            if self.find { self.used.iter().filter(|(f, _)| f == family).map(|(_, s)| s.clone()).collect() } else { Vec::new() };
        for style in db.styles(family) {
            if !styles.contains(&style) {
                styles.push(style);
            }
        }
        styles.into_iter().map(|s| (s.clone(), s)).collect()
    }
}

/// Find/Change › Glyph: the Find Glyph and Change Glyph groups, the Search picker, and Find Next, Change, Change All and
/// Change/Find, which send the glyphs as `glyph` and `changeGlyph`.
pub(super) fn glyph_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let used = document_fonts(app, ui);
    let mut find_families: Vec<String> = Vec::new();
    for (family, _) in &used {
        if !find_families.contains(family) {
            find_families.push(family.clone());
        }
    }
    let installed: Vec<String> = crate::panels::font_menu(app).into_iter().map(|f| f.family).collect();
    let pairs = |names: Vec<String>| names.into_iter().map(|n| (n.clone(), n)).collect::<Vec<_>>();
    let db = crate::panels::fonts(app);
    let scope = crate::panels::font_scope(app);
    let find_choices = FontChoices { families: pairs(find_families), used: used.clone(), find: true };
    let change_choices = FontChoices { families: pairs(installed), used, find: false };
    let mut entered = false;
    for (key, title, choices) in [(FIND, "Find Glyph", &find_choices), (CHANGE, "Change Glyph", &change_choices)] {
        FieldGroup::new(tr(title)).id_salt(("find_glyph_group", key)).show(ui, |ui, _| {
            entered |= glyph_group(ui, d, key, choices, &db, scope, lang);
        });
    }
    FieldGroup::new(tr("Search")).id_salt("find_glyph_search").show(ui, |ui, _| {
        scope_field(app, ui, d, lang);
    });
    let params = super::find_change_params(d);
    let mut found = params.clone();
    found["found"] = json!(true);
    let find_ready = complete(d.fields.get(FIND));
    let change_ready = find_ready && complete(d.fields.get(CHANGE));
    let selected = app.session.active().and_then(|st| st.selection.text).is_some_and(|t| !t.is_caret());
    // The status is stored in English and translated where it is shown, as on the Text page.
    let next_status = |r: Result<Value, String>| match r {
        Ok(Value::Null) => "No matches".to_string(),
        Ok(_) => "Found".to_string(),
        Err(e) => e,
    };
    let changed = |r: Result<Value, String>| match r {
        Ok(v) => format!("{} replacement(s) made", v["count"]),
        Err(e) => e,
    };
    let mut status = None;
    Row::new().id_salt("find_glyph_actions").show(ui, |ui, _| {
        if Button::new(tr("Find Next")).id_salt("find_glyph_next").enabled(find_ready).show(ui).clicked() || (entered && find_ready) {
            status = Some(next_status(app.run("find.next", params.clone())));
        }
        if Button::new(tr("Change")).id_salt("find_glyph_change").enabled(change_ready && selected).show(ui).clicked() {
            status = Some(changed(app.run("find.change", found.clone())));
        }
        if Button::new(tr("Change All")).id_salt("find_glyph_change_all").enabled(change_ready).show(ui).clicked() {
            status = Some(changed(app.run("find.change", params.clone())));
        }
        if Button::new(tr("Change/Find")).id_salt("find_glyph_change_find").enabled(change_ready && selected).show(ui).clicked() {
            let r = app.run("find.change", found.clone()).and_then(|_| app.run("find.next", params.clone()));
            status = Some(next_status(r));
        }
    });
    if let Some(status) = status {
        super::find_forms::set_status(d, status, None);
    }
    let status = d.s("status");
    if !status.is_empty() {
        message(ui, &find_change_status(lang, &status));
    }
}

/// One glyph group: Font Family, Font Style, the Glyph field with its Unicode value and the chooser, and the ID picker
/// with the glyph ID field. Whether Enter was pressed in one of its text fields.
fn glyph_group(
    ui: &mut Ui,
    d: &mut Dialog,
    key: &str,
    choices: &FontChoices,
    db: &designcraft_fonts::ScopedFonts<'_>,
    scope: u32,
    lang: &str,
) -> bool {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let family = get(d, key, "family");
    let style = get(d, key, "style");
    let shown_face = (family.clone(), style.clone());
    field(ui, &tr("Font Family:"), &format!("{key}.family"), |ui| {
        if let Some(next) = picker(ui, &format!("{key}.family"), &tr("Font Family:"), &family, &choices.families, true) {
            // The style stays when the new family has it, else becomes the family's first.
            let styles = choices.styles(db, &next);
            if !styles.iter().any(|(s, _)| *s == style) {
                set(d, key, "style", json!(styles.first().map(|(s, _)| s.clone()).unwrap_or_default()));
            }
            set(d, key, "family", json!(next));
        }
    });
    let family = get(d, key, "family");
    let style = get(d, key, "style");
    let styles = choices.styles(db, &family);
    field(ui, &tr("Font Style:"), &format!("{key}.style"), |ui| {
        if let Some(next) = picker(ui, &format!("{key}.style"), &tr("Font Style:"), &style, &styles, false) {
            set(d, key, "style", json!(next));
        }
    });
    let style = get(d, key, "style");
    let face = db.exact_face(&family, &style);
    // A new family or style draws the character with another glyph. With no face, or no character
    // to look up (a glyph picked by ID alone), the old font's ID names nothing here, so it clears.
    if shown_face != (family.clone(), style.clone()) {
        let gid = match (typed_glyph(&get(d, key, "char")), face.as_ref()) {
            (Some(c), Some(face)) => json!(face.glyph_for(c)),
            _ => Value::Null,
        };
        set(d, key, "gid", gid);
    }
    let glyph = get(d, key, "char");
    let shown = glyph.chars().next().filter(|_| glyph.chars().count() == 1);
    let code = shown.map(|c| format!("U+{:04X}", u32::from(c))).unwrap_or_default();
    let chooser_id = ui.make_persistent_id(("find_glyph_chooser", key));
    let was_open = ui.data(|m| m.get_temp::<bool>(chooser_id)).unwrap_or(false);
    let mut picked = None;
    let mut entered = false;
    let glyph_label = tr("Glyph:");
    Field::new(glyph_label.clone())
        .id_salt(("find_glyph_field", key.to_owned()))
        .help(Help::Text(tr("A character, or its Unicode value as U+20AC").into()))
        .show(ui, |ui, _| {
            Row::new().id_salt(("find_glyph_row", key.to_owned())).show(ui, |ui, _| {
                let out = TextField::new(glyph_label.clone(), Bind::given(glyph.clone()))
                    .id_salt(("find_glyph_char", key.to_owned()))
                    .limit(None::<usize>)
                    .submits()
                    .show(ui);
                entered |= out.submitted;
                if let Some(next) = out.events.committed().filter(|next| **next != glyph).cloned() {
                    let typed = typed_glyph(&next);
                    set(d, key, "char", json!(typed.map_or(next, String::from)));
                    let gid = typed.zip(face.as_ref()).map(|(c, face)| face.glyph_for(c));
                    set(d, key, "gid", json!(gid));
                }
                if !code.is_empty() {
                    Text::new(code.clone()).show(ui);
                }
                let choose = tr("Choose Glyph");
                let opener = IconButton::new(IconSpec::svg(crate::icons::id("panel-glyphs")))
                    .id_salt(("find_glyph_choose", key.to_owned()))
                    .label(choose.clone())
                    .tooltip(choose.clone())
                    .show(ui);
                let mut open = was_open != opener.clicked();
                Popover::new(choose.clone(), Bind::bound(&mut open)).opened_by(&opener.response).show(ui, |ui, _| {
                    Stack::new().id_salt(("find_glyph_chooser_grid", key.to_owned())).show(ui, |ui, _| {
                        let face_query = crate::panels::glyphs::FaceQuery::new(&family, &style, "");
                        let grid = crate::panels::glyphs::framework_grid(ui, lang, db, scope, face_query, CHOOSER_HEIGHT, false);
                        picked = grid.picked;
                    });
                });
                if picked.is_some() {
                    open = false;
                }
                // Escape closes the chooser; the keyboard goes back to the button that opened it.
                if was_open && !open && picked.is_none() {
                    opener.response.request_focus();
                }
                ui.data_mut(|m| m.insert_temp(chooser_id, open));
            });
        });
    if let Some(c) = picked {
        set(d, key, "char", json!(c.to_string()));
        set(d, key, "gid", json!(face.as_ref().map(|face| face.glyph_for(c))));
    }
    let by = if by_gid(d.fields.get(key)) { "gid" } else { "unicode" };
    let ids = [("unicode".to_owned(), tr("Unicode")), ("gid".to_owned(), tr("Glyph ID"))];
    field(ui, &tr("ID:"), &format!("{key}.by"), |ui| {
        if let Some(next) = picker(ui, &format!("{key}.by"), &tr("ID:"), by, &ids, false) {
            set(d, key, "by", json!(next));
        }
    });
    if by_gid(d.fields.get(key)) {
        let gid = d.fields.get(key).and_then(|g| g.get("gid")).and_then(Value::as_u64).map(|g| g.to_string()).unwrap_or_default();
        let gid_label = tr("Glyph ID:");
        field(ui, &gid_label, &format!("{key}.gid"), |ui| {
            let out = TextField::new(gid_label.clone(), Bind::given(gid.clone())).id_salt(("find_glyph_gid", key.to_owned())).submits().show(ui);
            entered |= out.submitted;
            if let Some(next) = out.events.landed().filter(|next| **next != gid).cloned() {
                match next.trim().parse::<u32>() {
                    Ok(n) => {
                        set(d, key, "gid", json!(n));
                        // The Glyph field shows the character the ID draws, and is empty when it draws none.
                        let c = face.as_ref().and_then(|f| f.char_for_glyph(n));
                        set(d, key, "char", json!(c.map(String::from).unwrap_or_default()));
                    }
                    Err(_) => set(d, key, "gid", Value::Null),
                }
            }
        });
    }
    entered
}
