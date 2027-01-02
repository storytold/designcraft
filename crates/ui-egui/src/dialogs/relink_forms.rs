//! Relink File Extension (`relinkExtension`) and the question before unlinking a missing graphic
//! (`unlinkMissing`), both from the Links panel's Link Options menu, and the status lines of the
//! relinks the Links panel starts.
//!
//! Relink File Extension relinks the chosen graphic, or every graphic whose file has the chosen
//! one's extension, to the file of the same name with the new extension in its own folder
//! (`links.relinkFolder {extension, assets, missingOnly: false}`). It needs file paths, so the
//! browser build has none.

use super::Dialog;
use super::framework::Form;
use crate::DesignApp;
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::Field;
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::text::TextField;
use egui::Ui;
use serde_json::{Value, json};

/// Relink File Extension's dialog id.
pub(crate) const EXTENSION: &str = "relinkExtension";
/// The dialog id of the question before a missing graphic is unlinked.
pub(crate) const UNLINK_MISSING: &str = "unlinkMissing";

pub(crate) const RELINK_EXTENSION: Form = Form::new(relink_extension).width(380.0);
pub(crate) const UNLINK_MISSING_FORM: Form = Form::new(unlink_missing).width(380.0).fixed_size();

/// Why the browser build can't relink by extension (an i18n key).
pub(crate) const NEEDS_DESKTOP: &str = "Needs the desktop app: the browser can't look for files by name";

/// The dialog's title (an i18n key).
pub(crate) fn title(id: &str) -> &'static str {
    if id == UNLINK_MISSING { "Unlink" } else { "Relink File Extension" }
}

fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_owned()
}

/// `links.relinkExtensionDialog {asset?}`: opens Relink File Extension for graphic `asset`, else
/// the selected placed graphic's.
pub(crate) fn open_relink_extension(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    const CMD: &str = "links.relinkExtensionDialog";
    if app.services.open_async.is_some() || cfg!(target_arch = "wasm32") {
        return Err(tr(app, NEEDS_DESKTOP));
    }
    let st = app.session.active().ok_or_else(|| format!("{CMD}: no document is open"))?;
    let asset = match p.get("asset") {
        None | Some(Value::Null) => st
            .selection
            .items
            .first()
            .and_then(|id| st.doc.item(*id))
            .and_then(|it| it.graphic())
            .map(|g| g.asset.0)
            .ok_or_else(|| format!("{CMD}: select a placed image or give `asset`"))?,
        Some(v) => v.as_u64().ok_or_else(|| format!("{CMD}: `asset` is an asset id"))?,
    };
    if !st.doc.assets.contains_key(&designcraft_doc::AssetId(asset)) {
        return Err(format!("{CMD}: no asset {asset}"));
    }
    app.ui.dialog = Some(Dialog::new(EXTENSION, json!({"uid": st.uid, "asset": asset, "extension": "", "all": false})));
    Ok(json!({"asset": asset}))
}

/// The question before graphic `asset` of document `uid`, named `name`, is unlinked while its
/// file is missing.
pub(crate) fn unlink_question(uid: u64, asset: u64, name: &str) -> Dialog {
    Dialog::new(UNLINK_MISSING, json!({"uid": uid, "asset": asset, "name": name}))
}

/// `Err` when another document than the one dialog `d` was opened over (its `uid`) is active:
/// its graphic ids are another document's, so nothing is changed.
fn same_document(app: &DesignApp, d: &Dialog) -> Result<(), String> {
    let uid = d.fields.get("uid").and_then(Value::as_u64);
    if uid.is_some() && app.session.active().map(|st| st.uid) != uid {
        return Err(tr(app, "The document this dialog was opened for is no longer the active one; nothing was changed"));
    }
    Ok(())
}

/// The dialog's status line (a refused extension), in the interface language.
fn status(app: &DesignApp, d: &Dialog) -> Option<String> {
    d.fields.get("status").and_then(Value::as_str).filter(|s| !s.is_empty()).map(|s| tr(app, s))
}

fn relink_extension(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let (label, all) = (tr(app, "New extension"), tr(app, "All graphics with the same extension"));
    let message = status(app, d);
    Stack::new().id_salt("relink_extension").fill_width().show(ui, |ui, _| {
        Field::new(label.clone()).id_salt("relink_extension_field").show(ui, |ui, _| {
            let mut text = d.s("extension");
            let out = TextField::new(label.clone(), Bind::given(text.clone())).id_salt("relink_extension_text").show(ui);
            for event in out.events {
                event.apply(&mut text);
            }
            if text != d.s("extension") {
                d.fields.insert("extension".into(), Value::String(text));
            }
        });
        let mut on = d.b("all");
        let out = Checkbox::new(Bind::given(on)).label(all.clone()).id_salt("relink_extension_all").show(ui);
        for event in out.events {
            event.apply(&mut on);
        }
        if on != d.b("all") {
            d.fields.insert("all".into(), json!(on));
        }
        if let Some(message) = message.clone() {
            Text::new(message).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

fn unlink_missing(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let text = tr(app, "{name} is missing. Unlinking keeps its preview (at most 1024 px) in the document instead of the file.")
        .replace("{name}", &d.s("name"));
    Text::new(text).sizing(Sizing::FillWidth).show(ui);
    None
}

/// The file name of a graphic's stored link (either separator), else its own name.
fn stored_name(a: &designcraft_doc::Asset) -> &str {
    let stored = a.link.as_deref().and_then(|link| link.rsplit(['/', '\\']).next()).filter(|name| !name.is_empty());
    stored.unwrap_or(&a.name)
}

/// The extension of the file name `name`, in lower case; `None` without one.
fn extension_of(name: &str) -> Option<String> {
    std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase())
}

/// Graphic `asset` and every other placed, linked graphic whose file has its extension (any case).
fn same_extension(app: &DesignApp, asset: u64) -> Vec<u64> {
    let Some(st) = app.session.active() else { return vec![asset] };
    let Some(wanted) = st.doc.assets.get(&designcraft_doc::AssetId(asset)).and_then(|a| extension_of(stored_name(a))) else {
        return vec![asset];
    };
    // Placed graphics that link to a file: a pasted graphic or one no placement uses has no
    // file to look for.
    let used = st.doc.used_assets();
    let mut ids: Vec<u64> = st
        .doc
        .assets
        .values()
        .filter(|a| a.link.is_some() && used.contains(&a.id) && extension_of(stored_name(a)).as_ref() == Some(&wanted))
        .map(|a| a.id.0)
        .collect();
    if !ids.contains(&asset) {
        ids.push(asset);
    }
    ids
}

/// Keeps dialog `d` open with `message` as its status line, announced.
fn keep_open(app: &mut DesignApp, mut d: Dialog, message: String) -> Result<Value, String> {
    d.fields.insert("status".into(), json!(message));
    d.announce_status = true;
    app.ui.dialog = Some(d);
    Err(message)
}

/// Relink File Extension's OK. A refused extension keeps the dialog open with the engine's reason.
pub(crate) fn confirm_extension(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    // The engine strips one leading `.` and refuses an empty or overlong extension.
    let extension = d.s("extension").trim().to_owned();
    let Some(asset) = d.fields.get("asset").and_then(Value::as_u64) else { return Ok(Value::Null) };
    if let Err(e) = same_document(app, &d) {
        app.status(e.clone());
        return Err(e);
    }
    let assets = if d.b("all") { same_extension(app, asset) } else { vec![asset] };
    match app.run("links.relinkFolder", json!({"extension": extension, "assets": assets, "missingOnly": false})) {
        Ok(v) => {
            relink_folder_status(app, &v);
            Ok(v)
        }
        Err(e) => keep_open(app, d, e),
    }
}

/// The unlink question's Unlink: the graphic keeps its preview in the document.
pub(crate) fn confirm_unlink(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let Some(asset) = d.fields.get("asset").and_then(Value::as_u64) else { return Ok(Value::Null) };
    if let Err(e) = same_document(app, &d) {
        app.status(e.clone());
        return Err(e);
    }
    run_unlink(app, asset)
}

/// `links.unlink {asset}`; its warning (a missing file's preview kept) or its error goes to the
/// status line.
pub(crate) fn run_unlink(app: &mut DesignApp, asset: u64) -> Result<Value, String> {
    let r = app.run("links.unlink", json!({"asset": asset})).inspect_err(|e| app.status_error("Unlink", e))?;
    if let Some(warning) = r["warning"].as_str() {
        app.status(warning.to_owned());
    }
    Ok(r)
}

/// The status line after a `links.relinkFolder` (Relink to Folder…, Relink File Extension…): how
/// many graphics were relinked, the found files that couldn't be read, and the files not found
/// (those graphics stay as they were).
pub(crate) fn relink_folder_status(app: &mut DesignApp, v: &Value) {
    let count = v["relinked"].to_string();
    let unread: Vec<&str> = v["failed"].as_array().map(|f| f.iter().filter_map(|f| f["name"].as_str()).collect()).unwrap_or_default();
    let not_found: Vec<&str> = v["notFound"].as_array().map(|n| n.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let mut msg = if unread.is_empty() {
        tr(app, "Relinked {count}").replace("{count}", &count)
    } else {
        tr(app, "Relinked {count}; couldn't read {files}").replace("{count}", &count).replace("{files}", &unread.join(", "))
    };
    if !not_found.is_empty() {
        msg.push_str(&tr(app, "; not found: {files}").replace("{files}", &not_found.join(", ")));
    }
    app.status(msg);
    app.show_warnings("Import Warnings", "", v);
}

/// The status line after Relink… (`r` is the `links.relink` result): the graphic and, with
/// `findOthers`, how many other missing graphics were relinked with it and how many stay missing.
/// The relink ends after the system's file dialog, away from the panel's focus, so it is announced.
pub(crate) fn relink_status(app: &mut DesignApp, r: &Value) {
    let text = crate::dialogs::find_missing::relinked_status(&app.ui.language, r);
    app.status(text.clone());
    app.show_warnings("Import Warnings", "", r);
    // Only the desktop's system file dialog ends the relink away from the window's focus; the
    // context is there once the first frame has run.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(ctx) = app.dialog_wake.get().cloned() {
        craft_ui_widgets::contract::announce(&ctx, text, craft_ui_widgets::contract::Politeness::Polite);
    }
}
