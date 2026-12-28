use super::{DesignApp, Value, json};
use crate::app::file_dialogs::{Bound, with_path};

/// Both the native Save continuation and explicit control paths use this same result handler.
pub(super) fn export_book_pdf(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let Some(path) = p.get("path").and_then(Value::as_str) else {
        return app.ask_save("Book.pdf", Bound::App, |app, path| export_book_pdf(app, &json!({"path":path})));
    };
    let result = app.run("book.exportPdf", json!({"path":path}));
    if let Ok(done) = &result {
        let said = app.with_hidden_note(&app.ui.status, done);
        app.status(said);
    }
    if let Err(error) = &result {
        app.ui.dialog = Some(crate::dialogs::Dialog::new(
            "alert",
            json!({
                "title":"Export Book to PDF…", "file":path, "message":error
            }),
        ));
    }
    result
}

/// Save in a browser: download the document in the Save documents as format, asking first when
/// that is IDML and IDML can't keep all of it; then run `after`.
pub(super) fn download_document(app: &mut DesignApp, after: super::run::After) -> Result<Value, String> {
    use super::run::LossyAnswer;
    let format = app.session.prefs.save_format;
    super::run::guard_idml_loss(app, format == designcraft_engine::SaveFormat::Idml, move |app, answer| match answer {
        LossyAnswer::SaveAnyway => {
            download_as(app, format)?;
            after(app)
        }
        LossyAnswer::SaveAsDesigncraft => {
            download_as(app, designcraft_engine::SaveFormat::Designcraft)?;
            after(app)
        }
        LossyAnswer::Cancel => after(app),
    })
}

/// Download the document as `format`: an IDML package (images embedded), or DesignCraft's own
/// format.
fn download_as(app: &mut DesignApp, format: designcraft_engine::SaveFormat) -> Result<Value, String> {
    let name = app.session.active().map(|d| format!("{}.{}", d.doc.title, format.extension())).ok_or("no document")?;
    let ser = match format {
        designcraft_engine::SaveFormat::Idml => app.run("file.exportIdml", json!({}))?,
        designcraft_engine::SaveFormat::Designcraft => app.run("file.serialize", json!({}))?,
    };
    let bytes = designcraft_engine::cmd::base64_decode(ser["base64"].as_str().unwrap_or_default());
    let download = app.services.download.as_mut().ok_or("no download service")?;
    download(&name, &bytes).map_err(|e| format!("could not download {name}: {e}"))?;
    // Marks the document saved; on the web the engine doesn't touch a file system. The question
    // about what IDML loses was asked above.
    app.run("file.saveAs", json!({"path": name, "allowLoss": true}))
}

/// Asks where to save `name`, then runs `export` with `p` and the chosen path.
#[track_caller]
fn ask_then_export(
    app: &mut DesignApp,
    name: &str,
    p: Value,
    export: impl FnOnce(&mut DesignApp, &Value) -> Result<Value, String> + 'static,
) -> Result<Value, String> {
    app.ask_save(name, Bound::Document, move |app, path| export(app, &with_path(&p, "path", path)))
}

pub(super) fn export_png(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let page = crate::control::page_index(p, crate::canvas::current_page(app).unwrap_or(0), st.doc.page_count())?;
    let page = designcraft_engine::cmd::image_page("app.exportPng", &st.doc, Some(page)).map_err(|e| e.to_string())?;
    let Some(path) = p.get("path").and_then(Value::as_str).map(str::to_string) else {
        // The page in view now is the one exported once the dialog answers.
        let name = format!("{}-p{}.png", st.doc.title, page + 1);
        let mut q = if p.is_object() { p.clone() } else { json!({}) };
        q["page"] = json!(page);
        return ask_then_export(app, &name, q, export_png);
    };
    let scale = p.get("scale").and_then(Value::as_f64).unwrap_or(2.0);
    let mut r = designcraft_render::Renderer::new();
    let img = r
        .render_page(
            &st.doc,
            &app.session.cache,
            page,
            scale,
            false,
            &designcraft_render::RenderOptions { printing_only: true, rich_black: app.session.prefs.rich_black_output, ..Default::default() },
        )
        .ok_or("no such page")?;
    let png = img.to_png();
    match app.services.write.as_mut() {
        Some(w) => w(&path, &png).map(|_| json!({"path": path, "width": img.width, "height": img.height})),
        None => Err("no writer".into()),
    }
}

/// File › Export Images…: pages or spreads as image files through `file.exportPng` or
/// `file.exportJpeg` (`format`: "png" or "jpeg"; the other options are theirs). Without a path it
/// asks where to save; several images become numbered files beside that name, and the files of
/// those that already exist are replaced only once the user has agreed. With a path it writes at
/// once.
pub(crate) fn export_images(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let png = p.get("format").and_then(Value::as_str) == Some("png");
    if p.get("path").and_then(Value::as_str).is_none() {
        let name = format!("{}.{}", st.doc.title, if png { "png" } else { "jpg" });
        return ask_then_export(app, &name, p.clone(), export_images_chosen);
    }
    write_image_files(app, p)
}

/// The images of an Export Images with `p`'s options, as the engine would number them, or why it
/// would refuse them: what the dialog checks before it asks for a file name.
pub(crate) fn image_labels(app: &DesignApp, p: &Value) -> Result<Vec<String>, String> {
    use designcraft_engine::EngineError;
    let png = p.get("format").and_then(Value::as_str) == Some("png");
    let mut params = if p.is_object() { p.clone() } else { json!({}) };
    if let Some(o) = params.as_object_mut() {
        o.remove("format");
    }
    designcraft_engine::cmd::image_labels(&app.session, png, &params).map_err(|e| match e {
        EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    })
}

/// The name is chosen: the numbered files that exist already are replaced only when the user says
/// so, as the Save panel's own question covers just the name it was given.
fn export_images_chosen(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let files = image_files(app, p);
    let p = p.clone();
    app.ask_replace_files(Bound::Document, &files, move |app, _| write_image_files(app, &p))
}

/// The files an Export Images of `p` (with its path) would write besides the path itself, which is the name the Save
/// panel already asked about: the numbered files of several images. Options the engine refuses give none: they are
/// refused again, with their message, when it writes.
fn image_files(app: &DesignApp, p: &Value) -> Vec<String> {
    let Some(path) = p.get("path").and_then(Value::as_str) else { return Vec::new() };
    let Ok(labels) = image_labels(app, p) else { return Vec::new() };
    let numbered = labels.len() > 1;
    labels.iter().map(|label| designcraft_engine::cmd::image_file_name(path, label, numbered)).filter(|file| file != path).collect()
}

/// Writes the images of `p` at its `path`.
fn write_image_files(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let png = p.get("format").and_then(Value::as_str) == Some("png");
    let path = p.get("path").and_then(Value::as_str).ok_or("no file name")?.to_string();
    let mut params = if p.is_object() { p.clone() } else { json!({}) };
    if let Some(o) = params.as_object_mut() {
        o.remove("format");
        o.remove("path");
    }
    let cmd = if png { "file.exportPng" } else { "file.exportJpeg" };
    let r = write_images(app, cmd, params, &path)?;
    let files = r["files"].as_array().map_or(0, Vec::len);
    let msg = crate::i18n::tr(&app.ui.language, "Exported {count} image file(s)").replace("{count}", &files.to_string());
    show_export_warnings(app, &path, &r);
    if r["warnings"].as_array().is_none_or(Vec::is_empty) {
        app.status(app.with_hidden_note(&msg, &r));
    }
    Ok(r)
}

/// The images `cmd` makes, written at `path` (numbered beside it when there are several). The
/// engine writes them where there is a file system; on the web they come back as bytes and go
/// through the download writer.
#[cfg(not(target_arch = "wasm32"))]
fn write_images(app: &mut DesignApp, cmd: &str, mut params: Value, path: &str) -> Result<Value, String> {
    params["path"] = json!(path);
    app.run(cmd, params)
}
#[cfg(target_arch = "wasm32")]
fn write_images(app: &mut DesignApp, cmd: &str, params: Value, path: &str) -> Result<Value, String> {
    let r = app.run(cmd, params)?;
    let images = r["images"].as_array().cloned().unwrap_or_default();
    let numbered = images.len() > 1;
    let mut files = Vec::new();
    for image in &images {
        let pages: Vec<u64> = image["pages"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        let label = match (pages.first(), pages.last()) {
            (Some(a), Some(b)) if a != b => format!("{a}-{b}"),
            (Some(a), _) => a.to_string(),
            _ => String::new(),
        };
        let name = designcraft_engine::cmd::image_file_name(path, &label, numbered);
        let bytes = designcraft_engine::cmd::base64_decode(image["base64"].as_str().unwrap_or_default());
        let w = app.services.write.as_mut().ok_or("no writer")?;
        w(&name, &bytes)?;
        files.push(json!({"path": name, "page": image["page"], "pages": image["pages"], "bytes": bytes.len()}));
    }
    Ok(keep_skipped(json!({"files": files, "pages": r["pages"], "warnings": r["warnings"]}), &r))
}

/// Export IDML: native paths go through the engine's checked writer; the web
/// exports bytes through the platform download writer.
pub(super) fn export_idml(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let Some(path) = p.get("path").and_then(Value::as_str).map(str::to_string) else {
        let name = format!("{}.idml", st.doc.title);
        return ask_then_export(app, &name, p.clone(), export_idml);
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let r = app.run("file.exportIdml", json!({"path": path}))?;
        show_export_warnings(app, &path, &r);
        Ok(r)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let r = app.run("file.exportIdml", json!({}))?;
        let bytes = designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap_or_default());
        let w = app.services.write.as_mut().ok_or("no writer")?;
        w(&path, &bytes)?;
        let out = json!({"path": path, "bytes": bytes.len(), "warnings": r["warnings"].as_array().cloned().unwrap_or_default()});
        show_export_warnings(app, &path, &out);
        Ok(out)
    }
}

/// Export EPUB / Text: ask for a path (default extension `ext`), run `cmd` without one and write
/// what it returns (`base64` or `text`) with the platform writer.
/// File › Export EPUB…: export through `file.exportEpub` (the first page as its cover) to `path`,
/// else to a file the user picks.
pub(crate) fn export_epub(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let mut q = if p.is_object() { p.clone() } else { json!({}) };
    if let Some(o) = q.as_object_mut() {
        o.entry("cover").or_insert(json!(true));
    }
    export_bytes(app, &q, "epub", "file.exportEpub")
}

/// Print Booklet's OK: `file.printBooklet` with the dialog's options, to a file the user picks. A
/// failure after the save dialog reopens `dialog` with the reason, so its options aren't lost.
pub(crate) fn print_booklet(app: &mut DesignApp, p: &Value, dialog: crate::dialogs::Dialog) -> Result<Value, String> {
    if p.get("path").and_then(Value::as_str).is_some() {
        return export_bytes(app, p, "pdf", "file.printBooklet");
    }
    let name = format!("{}.pdf", app.session.active().ok_or("no document")?.doc.title);
    ask_then_export(app, &name, p.clone(), move |app, q| {
        export_bytes(app, q, "pdf", "file.printBooklet").inspect_err(|e| {
            let mut d = dialog;
            d.fields.insert("status".into(), json!(e));
            d.announce_status = true;
            app.ui.dialog = Some(d);
        })
    })
}

pub(super) fn export_bytes(app: &mut DesignApp, p: &Value, ext: &str, cmd: &str) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let Some(path) = p.get("path").and_then(Value::as_str).map(str::to_string) else {
        let name = format!("{}.{ext}", st.doc.title);
        let (ext, cmd) = (ext.to_string(), cmd.to_string());
        return ask_then_export(app, &name, p.clone(), move |app, q| export_bytes(app, q, &ext, &cmd));
    };
    // The caller's options go to the engine command; the path is ours.
    let mut params = match p {
        Value::Object(o) => Value::Object(o.iter().filter(|(k, _)| k.as_str() != "path").map(|(k, v)| (k.clone(), v.clone())).collect()),
        _ => json!({}),
    };
    if cmd == "file.exportText" {
        let txt = craft_file_formats::detect(&path, &[]) == Some(craft_file_formats::Format::PlainText);
        params["format"] = json!(if txt { "txt" } else { "rtf" });
    }
    let r = app.run(cmd, params)?;
    let bytes = match r["text"].as_str() {
        Some(t) => t.as_bytes().to_vec(),
        None => designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap_or_default()),
    };
    let w = app.services.write.as_mut().ok_or("no writer")?;
    w(&path, &bytes)?;
    // `warnings` is always a list, empty when nothing was reported: the engine's export
    // contract pins `"warnings": []` for the page reports, and a format that has no report
    // of its own (text, XML) would otherwise answer `null` — the same thing said two ways.
    let out = keep_skipped(json!({"path": path, "bytes": bytes.len(), "warnings": r["warnings"].as_array().cloned().unwrap_or_default()}), &r);
    show_export_warnings(app, &path, &out);
    Ok(out)
}

/// What an export written to `path` left out or changed (`result["warnings"]`), shown to the user
/// as an import's warnings are; scripts and the CLI read them from the result.
fn show_export_warnings(app: &mut DesignApp, path: &str, result: &Value) {
    let file = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string());
    app.show_warnings("Export Warnings", &file, result);
    if result["skippedHidden"].as_u64().is_some_and(|n| n > 0) {
        // Without warnings the status line still holds an earlier message.
        let warned = result["warnings"].as_array().is_some_and(|w| !w.is_empty());
        app.status(app.with_hidden_note(if warned { app.ui.status.as_str() } else { "" }, result));
    }
}

/// `out`, a result made for the caller, with what the engine's result `r` says of hidden spreads.
fn keep_skipped(mut out: Value, r: &Value) -> Value {
    if let Some(n) = r.get("skippedHidden") {
        out["skippedHidden"] = n.clone();
    }
    out
}

/// View › Separations Preview (`view.separations`): updates the plate, the hidden plates and the
/// ink limit and reports the plates of the spread nearest the view center.
pub(super) fn separations_view(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let toggle = match p.get("toggle") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) => return Err(format!("`toggle`: an ink name, not {v}")),
    };
    if toggle.is_some() && (p.get("plate").is_some() || p.get("hide").is_some() || p.get("on") == Some(&Value::Bool(false))) {
        return Err("give `toggle` alone".into());
    }
    let mut sep = app.ui.separations.clone().unwrap_or_default();
    let mut on = app.ui.separations.is_some();
    // Names given are stored by the plate the current spread prints by that name (a spot named
    // `cyan` is not process Cyan), as the panel's plate rows send them. A name the spread doesn't
    // print, or any name with no spread separated, is stored by its PDF name, a process ink's in
    // title case, so one ink is always stored under one name.
    let names_given = matches!(p.get("plate"), Some(Value::String(_))) || matches!(p.get("hide"), Some(Value::Array(_)));
    let sheet = if app.session.active().is_some() && names_given { crate::separations::current_sheet(app).ok() } else { None };
    let plate_name = |s: &str| crate::separations::stored_name_on(sheet.as_deref(), s);
    match p.get("plate") {
        Some(Value::String(s)) if s.eq_ignore_ascii_case("all") || s.is_empty() => {
            sep.plate = None;
            sep.hidden.clear();
            on = true;
        }
        Some(Value::String(s)) => {
            sep.plate = Some(plate_name(s));
            on = true;
        }
        Some(Value::Null) => {
            sep.plate = None;
            on = false;
        }
        Some(v) => return Err(format!("`plate`: an ink name, \"all\" or null, not {v}")),
        None => {}
    }
    match p.get("hide") {
        None => {}
        Some(Value::Null) => {
            sep.hidden.clear();
            on = true;
        }
        Some(v) => {
            let names = v
                .as_array()
                .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
                .ok_or_else(|| format!("`hide`: a list of ink names, not {v}"))?;
            sep.hidden.clear();
            for name in names {
                let name = plate_name(name);
                if !sep.hidden.contains(&name) {
                    sep.hidden.push(name);
                }
            }
            on = true;
        }
    }
    match p.get("inkLimit") {
        Some(Value::Null) => sep.ink_limit = None,
        Some(v) => {
            let l = v.as_f64().filter(|l| l.is_finite() && *l >= 0.0).ok_or_else(|| format!("`inkLimit`: a percentage, not {v}"))?;
            sep.ink_limit = Some(l as f32);
            on = true;
        }
        None => {}
    }
    on |= sep.ink_limit.is_some() || toggle.is_some();
    if let Some(v) = p.get("on").and_then(Value::as_bool) {
        on = v;
    }
    let mut warning = None;
    if on && let Some(name) = &toggle {
        if app.session.active().is_none() {
            return Err("no document".into());
        }
        let sheet = crate::separations::current_sheet(app)?;
        sep.toggle(name, &sheet);
        if sheet.ink(name).is_none() {
            warning = Some(format!("this spread prints no `{name}` plate"));
        }
    }
    // Turned off, the preview forgets its view: on again it starts with every plate shown.
    app.ui.separations = on.then_some(sep.clone());
    let mut out = json!({"on": on, "plate": sep.plate.as_deref().unwrap_or("all"), "inkLimit": sep.ink_limit, "hidden": sep.hidden});
    if on && app.session.active().is_some() {
        match crate::separations::current_sheet(app) {
            Ok(sheet) => {
                if let Some(name) = &sep.plate
                    && sheet.named(name).is_none()
                {
                    warning = Some(format!("this spread prints no `{name}` plate"));
                }
                out["spread"] = json!(sheet.spread);
                out["dpi"] = json!(sheet.plates.dpi);
                out["inks"] = sheet.inks().into_iter().map(|(name, spot)| json!({"name": name, "spot": spot})).collect();
                out["shown"] = json!(sep.shown(&sheet));
            }
            Err(e) => out["error"] = json!(e),
        }
    }
    if let Some(w) = warning {
        out["warning"] = json!(w);
    }
    Ok(out)
}

/// File › Export PDF…: ask for a path, export through `file.exportPdf` and write the bytes with the
/// platform writer (a download on the web). The name the export writes under is the one the
/// document's next export proposes (#2712).
pub(crate) fn export_pdf(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    export_pdf_named(app, p, true)
}

/// As [`export_pdf`], but `remember_name` says whether the name this export reads and writes is
/// the one the document's next *Export PDF…* proposes (#2712). The interactive PDF export keeps
/// its own naming: it neither reads nor writes that memory.
pub(super) fn export_pdf_named(app: &mut DesignApp, p: &Value, remember_name: bool) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let Some(path) = p.get("path").and_then(Value::as_str).map(str::to_string) else {
        // A supplied title names the file, as it does in the dialog; else the name the document's
        // last export saved under, unchanged (#2712); else the document's own name.
        let name = match p.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            Some(title) => format!("{title}.pdf"),
            None if remember_name => app.pdf_export_name().map_or_else(|| format!("{}.pdf", st.doc.title), str::to_owned),
            None => format!("{}.pdf", st.doc.title),
        };
        return ask_then_export(app, &name, p.clone(), move |app, q| export_pdf_named(app, q, remember_name));
    };
    let mut params = if p.is_object() { p.clone() } else { json!({}) };
    if let Some(o) = params.as_object_mut() {
        o.remove("path");
    }
    // A preset or the document's stored settings supply these themselves; a default here would override them.
    let named = params.get("preset").is_some_and(|v| !v.is_null()) || params.get("useDocumentSettings").and_then(Value::as_bool) == Some(true);
    if let Some(o) = params.as_object_mut().filter(|_| !named) {
        o.entry("bleed").or_insert(json!(true));
        o.entry("tagged").or_insert(json!(true));
        if app.ui.pdf_export.uses_global_flatten() && !app.ui.flattener.is_empty() {
            o.entry("flatten").or_insert(json!(app.ui.flattener));
        }
    }
    let r = app.run("file.exportPdf", params)?;
    let bytes = designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap_or_default());
    let w = app.services.write.as_mut().ok_or("no writer")?;
    w(&path, &bytes)?;
    // The name this export wrote under is the one the document's next export proposes (#2712); a
    // write that failed leaves the previous name in place.
    if remember_name {
        app.remember_pdf_export_name(&path);
    }
    let out = keep_skipped(json!({"path": path, "bytes": bytes.len(), "pages": r["pages"], "warnings": r["warnings"]}), &r);
    show_export_warnings(app, &path, &out);
    Ok(out)
}
