#[cfg(not(target_arch = "wasm32"))]
use super::DocState;
#[cfg(not(target_arch = "wasm32"))]
use super::bytes::from_bytes;
use super::bytes::{bytes_for_path, title_from_path, with_save_extension};
#[cfg(not(target_arch = "wasm32"))]
use super::open::document_fonts;
#[cfg(test)]
use super::place::image_place_tests;
use super::{Arc, Document, EngineError, Result, Session, Value, bad, json, str_param};

/// Undo and redo swap whole documents; the saved file's title stays as it is now.
pub(crate) fn keep_title(now: &Document, to: &mut Arc<Document>) {
    if to.title != now.title {
        Arc::make_mut(to).title.clone_from(&now.title);
    }
}

pub(super) fn file_save(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc_mut()?;
    // Saving to the document's own file keeps its name, even one opened without the extension.
    let path = str_param(p, "path")
        .map(with_save_extension)
        .or_else(|| st.path.clone())
        .ok_or_else(|| bad("file.save", "missing `path` (document has never been saved)"))?;
    // Before anything about the document changes: a refused save leaves it as it was.
    crate::file_access::check_write(&path).map_err(EngineError::Other)?;
    // Prepare paths for the destination without changing the live document until persistence succeeds.
    let destination = std::path::Path::new(&path);
    let from = st.path.as_deref().map(std::path::Path::new);
    let linked = crate::cmd::native_links::for_destination(&st.doc, from, destination);
    let links_changed = linked.is_some();
    let mut saved = linked.unwrap_or_else(|| (*st.doc).clone());
    let title_changed = title_from_path(destination).is_some_and(|title| {
        if saved.title != title {
            saved.title = title;
            true
        } else {
            false
        }
    });
    crate::cmd::datamerge::refresh_relative_paths(&mut saved, destination);
    // Proxies the background job hasn't made yet are made here, on this thread: the save is
    // synchronous. The document keeps them.
    let proxied = crate::cmd::native_links::with_proxies(&saved, || false);
    let proxies_made = proxied.is_some();
    let saved = proxied.unwrap_or(saved);
    let changed = links_changed || proxies_made || title_changed || saved.data_merge != st.doc.data_merge;
    let saved = if changed { Arc::new(saved) } else { st.doc.clone() };
    let mut warnings = crate::cmd::native_links::web_save_warnings(&saved);
    let allow_loss = p.get("allowLoss").and_then(Value::as_bool).unwrap_or(false);
    let (bytes, written) = bytes_for_path(&saved, &path, &s.cache, allow_loss)?;
    warnings.extend(written);
    #[cfg(not(target_arch = "wasm32"))]
    let (disk_version, _) = s.write_document_disk_version(&path, &bytes)?;
    let st = s.doc_mut()?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        st.disk_version = Some(disk_version);
    }
    // Images saved as links let go of their bytes; linked files resolve against the new file.
    let doc = crate::cmd::native_links::after_save(&saved, destination).map_or(saved, Arc::new);
    if !Arc::ptr_eq(&doc, &st.doc) {
        st.doc = doc;
        st.bump_revision();
    }
    st.path = Some(path.clone());
    st.saved_revision = st.revision;
    st.saved_doc = st.doc.clone();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let recovery_dir = s.recovery_dir.clone();
        let index = s.active_index().ok_or(EngineError::NoDocument)?;
        crate::recovery::discard_document(s, index, recovery_dir.as_deref());
        s.prefs.note_recent_file(&path);
        // The document is written; a Book TOC freshness that could not be recorded is a warning.
        if let Some(warning) = crate::cmd::book::finish_toc_save(s) {
            warnings.push(warning.clone());
            return Ok(json!({"path": path, "bytes": bytes.len(), "warnings": warnings, "bookTocWarning": warning}));
        }
    }
    Ok(json!({"path": path, "bytes": bytes.len(), "warnings": warnings}))
}

/// `file.saveACopy`: the document written to `path` without changing which file it is or its
/// unsaved state. With `embedLinks`, every linked file is copied in: a document that opens
/// anywhere.
pub(super) fn file_save_a_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").ok_or_else(|| bad("file.saveACopy", "missing `path`"))?;
    let path = with_save_extension(path);
    let embed = match p.get("embedLinks") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("file.saveACopy", "`embedLinks` must be true or false"))?,
    };
    let st = s.doc()?;
    let destination = std::path::Path::new(&path);
    let from = st.path.as_deref().map(std::path::Path::new);
    let mut copy = crate::cmd::native_links::for_destination(&st.doc, from, destination).unwrap_or_else(|| (*st.doc).clone());
    if let Some(title) = title_from_path(destination) {
        copy.title = title;
    }
    crate::cmd::datamerge::refresh_relative_paths(&mut copy, destination);
    if embed {
        crate::cmd::native_links::embed_linked(&mut copy, "file.saveACopy")?;
    }
    if let Some(proxied) = crate::cmd::native_links::with_proxies(&copy, || false) {
        copy = proxied;
    }
    let mut warnings = crate::cmd::native_links::web_save_warnings(&copy);
    let allow_loss = p.get("allowLoss").and_then(Value::as_bool).unwrap_or(false);
    let (bytes, written) = bytes_for_path(&copy, &path, &s.cache, allow_loss)?;
    warnings.extend(written);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (disk_version, own) = s.write_document_disk_version(&path, &bytes)?;
        if own {
            s.doc_mut()?.disk_version = Some(disk_version);
        }
    }
    Ok(json!({"path": path, "bytes": bytes.len(), "warnings": warnings}))
}

/// Which access a recovery command needs to the folder it is given.
#[derive(Clone, Copy)]
pub(super) enum FolderAccess {
    Read,
    Write,
    ReadWrite,
}

/// The recovery folder: `dir` when the command names one, else the session's own (set by the
/// host application, so not the automation roots' business). A named folder is checked against
/// the roots for `access`.
pub(super) fn recovery_dir(s: &Session, p: &Value, access: FolderAccess) -> Result<std::path::PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, p, access);
        Err(EngineError::Other("no recovery folder on the web".into()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(named) = str_param(p, "dir") else {
            return s.recovery_dir.clone().ok_or_else(|| bad("file.recovery", "no recovery folder (give `dir`)"));
        };
        if matches!(access, FolderAccess::Read | FolderAccess::ReadWrite) {
            crate::file_access::check_read(named).map_err(EngineError::Other)?;
        }
        if matches!(access, FolderAccess::Write | FolderAccess::ReadWrite) {
            crate::file_access::check_write(named).map_err(EngineError::Other)?;
        }
        Ok(std::path::PathBuf::from(named))
    }
}

pub(super) fn can_revert(s: &Session) -> std::result::Result<(), String> {
    match s.active() {
        Some(d) if d.path.is_some() && d.is_dirty() => Ok(()),
        Some(d) if d.path.is_none() => Err("the document has never been saved".into()),
        Some(_) => Err("no changes since the last save".into()),
        None => Err("no document open".into()),
    }
}

pub(super) fn file_revert(s: &mut Session, _: &Value) -> Result<Value> {
    let path = s.doc()?.path.clone().ok_or_else(|| bad("file.revert", "the document has never been saved"))?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let bytes = crate::io::read_file(&path).map_err(EngineError::Other)?;
        let disk_version = crate::disk_version::DiskVersion::read(&path, &bytes)?;
        // As opened again: the fonts beside it now (unchanged files are shared, not read again),
        // loaded first so an IDML's glyph bullets find a font it ships, and its linked files found again.
        let (fonts, _, _) = document_fonts(&path);
        let font_scope = fonts.as_ref().map_or(0, |scope| scope.0);
        let mut d = if craft_file_formats::detect(&path, &bytes) == Some(craft_file_formats::Format::Idml) {
            crate::cmd::interchange::import_idml_confined(&bytes, Some(std::path::Path::new(&path)), font_scope)
                .map_err(|e| EngineError::Other(e.to_string()))?
        } else {
            from_bytes(&bytes)?
        };
        d.font_scope = font_scope;
        if let Some(title) = title_from_path(std::path::Path::new(&path)) {
            d.title = title;
        }
        let links = crate::cmd::native_links::resolve(&mut d, Some(std::path::Path::new(&path)), true);
        let uid = s.doc()?.uid;
        let recovery_dir = s.recovery_dir.clone();
        let index = s.active_index().ok_or(EngineError::NoDocument)?;
        let mut fresh = DocState::new(d, Some(path.clone()));
        fresh.disk_version = Some(disk_version);
        fresh.fonts = fonts;
        fresh.uid = uid;
        crate::cmd::native_links::start(&mut fresh, links);
        // A new state has a revision no state had before, so caches don't show the old document.
        crate::recovery::discard_document(s, index, recovery_dir.as_deref());
        let old = std::mem::replace(s.doc_mut()?, fresh);
        // The Book TOC this document held was confirmed for the edits just discarded.
        crate::cmd::book::discard_pending_toc(s, old.uid);
        s.guard_save_removed_history(old.uid, old.history);
        s.sync_tool_doc();
        Ok(json!({"path": path}))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, path);
        Err(EngineError::Other("revert isn't available on the web".into()))
    }
}

#[cfg(test)]
mod save_tests {
    use serde_json::json;

    use crate::Session;
    use crate::cmd::file::FAIL_TO_BYTES;

    /// Saving over an existing document replaces it whole and leaves nothing beside it.
    #[test]
    fn save_replaces_the_existing_file_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("dc-save-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.designcraft");
        std::fs::write(&path, vec![b'x'; 1 << 20]).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Saved whole", "caret": false})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("file.saveACopy", &json!({"path": path.to_string_lossy()})).unwrap();
        let saved = super::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved.stories.values().any(|st| st.text == "Saved whole"));
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["doc.designcraft"], "no temporary file is left");
        // A folder that doesn't exist: an error naming the path.
        let missing = dir.join("missing").join("doc.designcraft");
        let e = s.execute("file.save", &json!({"path": missing.to_string_lossy()})).unwrap_err();
        assert!(e.to_string().contains("missing"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A document that can't be written is an error: the file on disk, the unsaved state and the
    /// recovery checkpoint all stay as they were.
    #[test]
    fn a_save_that_cannot_write_the_document_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("dc-save-fails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.designcraft");
        let recovery = dir.join("recovery");
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        let before = std::fs::read(&path).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Unsaved", "caret": false})).unwrap();
        s.execute("file.recovery.save", &json!({"dir": recovery.to_string_lossy()})).unwrap();
        let checkpoint = recovery.join(format!("{}.designcraft", s.doc().unwrap().uid));
        assert!(checkpoint.exists());

        FAIL_TO_BYTES.with(|f| f.set(true));
        let save = s.execute("file.save", &json!({}));
        let copy = s.execute("file.saveACopy", &json!({"path": dir.join("copy.designcraft").to_string_lossy()}));
        let save_as = s.execute("file.saveAs", &json!({"path": dir.join("other.designcraft").to_string_lossy()}));
        let serialized = s.execute("file.serialize", &json!({}));
        FAIL_TO_BYTES.with(|f| f.set(false));

        let e = save.unwrap_err();
        assert!(e.to_string().contains("could not write the document"), "{e}");
        assert!(copy.is_err() && serialized.is_err(), "no empty copy and no empty download");
        assert_eq!(std::fs::read(&path).unwrap(), before, "the saved file is untouched");
        assert!(!dir.join("copy.designcraft").exists());
        assert!(save_as.is_err() && !dir.join("other.designcraft").exists());
        assert!(!s.prefs.recent_files.iter().any(|p| p.ends_with("other.designcraft")), "a failed Save As isn't a recent file");
        assert!(s.doc().unwrap().is_dirty(), "the document still has unsaved changes");
        assert!(checkpoint.exists(), "the recovery checkpoint stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1050: a placement whose coordinates overflow to infinity is refused, and Save refuses a
    /// document holding a non-finite rect anyway, leaving the file on disk as it was.
    #[test]
    fn non_finite_coordinates_are_refused_and_never_saved() {
        let image = super::image_place_tests::image_file().unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let e = s.execute("file.place", &json!({"path": image.path(), "x": 1e308, "width": 1e308})).unwrap_err();
        assert!(e.to_string().contains("finite"), "{e}");
        assert!(s.doc().unwrap().doc.all_items().is_empty(), "nothing is placed");

        let dir = std::env::temp_dir().join(format!("dc-save-non-finite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.designcraft");
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        let before = std::fs::read(&path).unwrap();
        let id = designcraft_doc::ItemId(s.execute("frame.create", &json!({"rect": [36, 36, 300, 200]})).unwrap()["id"].as_u64().unwrap());
        let st = s.doc_mut().unwrap();
        let infinite = designcraft_geom::Rect::new(36.0, 36.0, f64::INFINITY, 200.0);
        std::sync::Arc::make_mut(&mut st.doc).item_mut(id).unwrap().path = designcraft_geom::shapes::rectangle(infinite);
        let e = s.execute("file.save", &json!({})).unwrap_err();
        assert!(e.to_string().contains("not a finite number"), "{e}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "the saved file is untouched");
        assert!(s.doc().unwrap().is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn revert_clears_active_export_area_drag() {
        use designcraft_geom::Point;
        use designcraft_tools::{Mods, PointerEvent, PointerKind};

        let dir = std::env::temp_dir().join(format!("dc-revert-export-area-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.designcraft");

        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "width": 200, "height": 120})).unwrap();
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap();

        let (uid, epoch) = {
            let st = s.doc().unwrap();
            (st.uid, st.identity_epoch)
        };
        let view = crate::tooling::ViewInfo::default();
        s.set_tool("exportArea");
        s.pointer(&PointerEvent { kind: PointerKind::Down, pos: Point::new(10.0, 10.0), mods: Mods::default(), clicks: 1 }, view).unwrap();
        assert!(s.tool.busy(), "press starts exportArea drag");

        s.execute("file.revert", &json!({})).unwrap();
        let after = s.doc().unwrap();
        assert_eq!(after.uid, uid);
        assert_ne!(after.identity_epoch, epoch);
        assert!(!s.tool.busy(), "revert clears active exportArea drag immediately");

        s.pointer(&PointerEvent { kind: PointerKind::Up, pos: Point::new(90.0, 70.0), mods: Mods::default(), clicks: 1 }, view).unwrap();
        assert!(s.ui_requests.is_empty(), "pre-revert press must not emit exportImages on release");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
