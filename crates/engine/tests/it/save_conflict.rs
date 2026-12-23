//! Own synthetic documents on disk, exercised through the engine command API.
use designcraft_engine::Session;
use serde_json::json;
use std::sync::Arc;

fn edit(s: &mut Session, text: &str) {
    s.execute("frame.create", &json!({"rect":[36,36,200,100],"content":"text","text":text,"caret":false})).unwrap();
}
fn open(path: &std::path::Path) -> Session {
    let mut s = Session::new();
    s.execute("file.open", &json!({"path":path})).unwrap();
    s
}
fn seed(path: &std::path::Path) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    edit(&mut s, "Original");
    s.execute("file.saveAs", &json!({"path":path})).unwrap();
}
#[test]
fn stale_save_preserves_the_other_session_and_all_unsaved_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.designcraft");
    seed(&path);
    let mut first = open(&path);
    let mut stale = open(&path);
    edit(&mut first, "First writer");
    first.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    edit(&mut stale, "Unsaved second writer");
    let doc = stale.doc().unwrap().doc.clone();
    let revision = stale.doc().unwrap().revision;
    let saved = stale.doc().unwrap().saved_doc.clone();
    let history = stale.doc().unwrap().history.undo.len();
    let saved_revision = stale.doc().unwrap().saved_revision;
    let refused = stale.execute("file.save", &json!({}));
    assert!(refused.is_err(), "a stale session must not overwrite another writer");
    assert!(refused.unwrap_err().to_string().contains("onDiskChanged"));
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    assert!(stale.doc().unwrap().is_dirty());
    assert_eq!(stale.doc().unwrap().revision, revision);
    assert!(Arc::ptr_eq(&stale.doc().unwrap().doc, &doc));
    assert!(Arc::ptr_eq(&stale.doc().unwrap().saved_doc, &saved));
    assert_eq!(stale.doc().unwrap().saved_revision, saved_revision);
    assert_eq!(stale.doc().unwrap().history.undo.len(), history);
    stale.execute("edit.undo", &json!({})).unwrap();
    assert!(!stale.doc().unwrap().doc.stories.values().any(|s| s.text == "Unsaved second writer"));
    stale.execute("edit.redo", &json!({})).unwrap();
    stale.execute("file.revert", &json!({})).unwrap();
    edit(&mut stale, "After reload");
    stale.execute("file.save", &json!({})).unwrap();
    stale.execute("file.save", &json!({})).unwrap();
}
#[test]
fn a_worker_open_keeps_the_version_read_before_the_file_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("staged.designcraft");
    seed(&path);
    let read = designcraft_engine::cmd::read_document(path.to_str().unwrap(), &std::sync::atomic::AtomicBool::new(false)).unwrap();
    let mut writer = open(&path);
    edit(&mut writer, "Written while opening");
    writer.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    let mut stale = Session::new();
    stale.stage_open(read);
    stale.execute("file.open", &json!({"path":path})).unwrap();
    edit(&mut stale, "Staged stale edit");
    assert!(stale.execute("file.save", &json!({})).is_err(), "installing a worker result must not trust newer disk bytes");
    assert_eq!(std::fs::read(&path).unwrap(), disk);
}

#[test]
fn aliases_and_copies_cannot_bypass_an_own_file_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.designcraft");
    seed(&path);
    let mut stale = open(&path);
    let mut other = open(&path);
    edit(&mut stale, "Unsaved");
    edit(&mut other, "Other writer");
    other.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    let mut aliases = vec![path.clone()];
    aliases.push(dir.path().join(".").join("shared.designcraft"));
    #[cfg(windows)]
    aliases.push(std::path::PathBuf::from(path.to_str().unwrap().to_ascii_uppercase()));
    for alias in aliases {
        for command in ["file.save", "file.saveAs", "file.saveACopy"] {
            assert!(stale.execute(command, &json!({"path":alias})).is_err(), "{command} must protect the same destination through aliases");
            assert_eq!(std::fs::read(&path).unwrap(), disk);
            assert!(stale.doc().unwrap().is_dirty());
        }
    }
}

#[test]
fn changed_bytes_and_deleted_targets_require_a_different_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("changed.designcraft");
    seed(&path);
    let mut s = open(&path);
    edit(&mut s, "Keep in memory");
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut changed = std::fs::read(&path).unwrap();
    changed[0] ^= 1;
    std::fs::write(&path, &changed).unwrap();
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    assert!(s.execute("file.save", &json!({})).is_err(), "same length and mtime must not hide changed content");
    assert_eq!(std::fs::read(&path).unwrap(), changed);
    std::fs::remove_file(&path).unwrap();
    assert!(s.execute("file.save", &json!({})).is_err(), "a missing own file must not be recreated silently");
    assert!(!path.exists());
    let copy = dir.path().join("different.designcraft");
    std::fs::write(&copy, b"explicitly replace this different target").unwrap();
    s.execute("file.saveAs", &json!({"path":copy})).unwrap();
    s.execute("file.save", &json!({})).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
    assert!(!path.exists());
    s.execute("file.open", &json!({"path":copy})).unwrap();
    assert!(s.doc().unwrap().doc.stories.values().any(|s| s.text == "Keep in memory"));
}

#[test]
fn genuine_save_as_respects_separate_read_and_write_roots() {
    use designcraft_engine::file_access::{AutomationRoots, confine};
    let source = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let original = source.path().join("original.designcraft");
    seed(&original);
    let mut s = open(&original);
    edit(&mut s, "Write-only Save As");
    let path = output.path().join("new.designcraft");
    let roots = AutomationRoots::new(&[source.path()], &[output.path()]).unwrap().unwrap();
    confine(Some(&roots), || s.execute("file.saveAs", &json!({"path":path}))).unwrap();
    edit(&mut s, "Repeat save in write-only root");
    confine(Some(&roots), || s.execute("file.save", &json!({}))).unwrap();
    let disk = std::fs::read(&path).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
    // Internal verification must not grant ordinary read access, even to the same file.
    let unrelated = output.path().join("unrelated.designcraft");
    std::fs::write(&unrelated, &disk).unwrap();
    for denied in [&path, &unrelated] {
        assert!(confine(Some(&roots), || s.execute("file.open", &json!({"path":denied}))).is_err());
    }
    edit(&mut s, "Keep this unsaved edit");
    let mut other = open(&path);
    edit(&mut other, "Other writer");
    other.execute("file.save", &json!({})).unwrap();
    let newer = std::fs::read(&path).unwrap();
    let error = confine(Some(&roots), || s.execute("file.save", &json!({}))).unwrap_err();
    assert!(error.to_string().contains("onDiskChanged"));
    assert_eq!(std::fs::read(&path).unwrap(), newer);
    assert!(s.doc().unwrap().is_dirty());
    assert!(confine(Some(&roots), || s.execute("file.saveAs", &json!({"path":original}))).is_err(), "write authority remains required");
}

#[test]
fn opened_idml_and_staged_idml_saves_keep_the_read_version() {
    for direct in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.idml");
        seed(&path);
        let mut stale = Session::new();
        stale.prefs.save_format = designcraft_engine::SaveFormat::Idml;
        let mut writer = Session::new();
        writer.prefs.save_format = designcraft_engine::SaveFormat::Idml;
        writer.execute("file.open", &json!({"path":path})).unwrap();
        if direct {
            stale.execute("file.openIdml", &json!({"path":path})).unwrap();
        } else {
            let read = designcraft_engine::cmd::read_document(path.to_str().unwrap(), &std::sync::atomic::AtomicBool::new(false)).unwrap();
            stale.stage_open(read);
        }
        edit(&mut writer, "IDML writer");
        writer.execute("file.save", &json!({})).unwrap();
        if !direct {
            stale.execute("file.open", &json!({"path":path})).unwrap();
        }
        let disk = std::fs::read(&path).unwrap();
        assert!(designcraft_idml::is_idml(&disk));
        edit(&mut stale, "Unsaved IDML");
        assert!(stale.execute("file.save", &json!({})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), disk);
        stale.execute("file.revert", &json!({})).unwrap();
        edit(&mut stale, "After IDML revert");
        stale.execute("file.save", &json!({})).unwrap();
    }
}

fn pathless_idml_conflict(direct: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("import.idml");
    seed(&path);
    let mut stale = Session::new(); // Native save preference deliberately leaves imports pathless.
    if direct {
        stale.execute("file.openIdml", &json!({"path":path})).unwrap();
    } else {
        let read = designcraft_engine::cmd::read_document(path.to_str().unwrap(), &std::sync::atomic::AtomicBool::new(false)).unwrap();
        stale.stage_open(read);
    }
    let mut writer = Session::new();
    writer.prefs.save_format = designcraft_engine::SaveFormat::Idml;
    writer.execute("file.open", &json!({"path":path})).unwrap();
    edit(&mut writer, "Newer IDML on disk");
    writer.execute("file.save", &json!({})).unwrap();
    if !direct {
        // The installed document must remember the bytes read before the worker completed.
        stale.execute("file.open", &json!({"path":path})).unwrap();
    }
    assert!(stale.doc().unwrap().path.is_none());
    edit(&mut stale, "Unsaved pathless IDML");
    let disk = std::fs::read(&path).unwrap();
    let doc = stale.doc().unwrap().doc.clone();
    let saved = stale.doc().unwrap().saved_doc.clone();
    let revision = stale.doc().unwrap().revision;
    let history = stale.doc().unwrap().history.undo.len();
    let ordinary = stale.execute("file.save", &json!({})).unwrap_err().to_string();
    assert!(ordinary.contains("missing `path`"), "ordinary Save must still ask for a destination: {ordinary}");
    for command in ["file.saveAs", "file.saveACopy"] {
        let error = stale.execute(command, &json!({"path":path})).unwrap_err().to_string();
        assert!(error.contains("onDiskChanged"), "{command}: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), disk);
        let st = stale.doc().unwrap();
        assert!(st.path.is_none() && st.is_dirty());
        assert!(Arc::ptr_eq(&st.doc, &doc) && Arc::ptr_eq(&st.saved_doc, &saved));
        assert_eq!(st.revision, revision);
        assert_eq!(st.history.undo.len(), history);
    }
    let copy = dir.path().join("separate.idml");
    std::fs::write(&copy, b"a deliberately different destination").unwrap();
    stale.execute("file.saveACopy", &json!({"path":copy})).unwrap();
    assert!(designcraft_idml::is_idml(&std::fs::read(&copy).unwrap()));
    assert!(stale.doc().unwrap().path.is_none() && stale.doc().unwrap().is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    assert!(stale.execute("file.saveAs", &json!({"path":path})).is_err(), "a separate copy must not forget the source version");
    stale.execute("file.saveAs", &json!({"path":copy})).unwrap();
    assert!(!stale.doc().unwrap().is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    assert!(open(&copy).doc().unwrap().doc.stories.values().any(|s| s.text == "Unsaved pathless IDML"));
}

#[test]
fn a_staged_pathless_idml_keeps_its_source_version() {
    pathless_idml_conflict(false);
}

#[test]
fn a_direct_pathless_idml_keeps_its_source_version() {
    pathless_idml_conflict(true);
}

#[test]
fn unchanged_pathless_idml_can_be_copied_or_saved_back_explicitly() {
    for command in ["file.open", "file.openIdml"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unchanged.idml");
        seed(&path);
        let mut s = Session::new();
        s.execute(command, &json!({"path":path})).unwrap();
        assert!(s.doc().unwrap().path.is_none());
        edit(&mut s, "Explicit same-source copy");
        s.execute("file.saveACopy", &json!({"path":path})).unwrap();
        assert!(s.doc().unwrap().path.is_none() && s.doc().unwrap().is_dirty());
        // A successful own-source copy must update its fingerprint even while still pathless.
        edit(&mut s, "Explicit same-source save");
        s.execute("file.saveAs", &json!({"path":path})).unwrap();
        assert_eq!(s.doc().unwrap().path.as_deref(), path.to_str());
        assert!(!s.doc().unwrap().is_dirty());
        s.execute("file.save", &json!({})).unwrap();
        assert!(open(&path).doc().unwrap().doc.stories.values().any(|s| s.text == "Explicit same-source save"));
    }
}

#[test]
fn browser_idml_bytes_and_other_file_names_remain_pathless() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("browser.idml");
    seed(&source);
    let bytes = std::fs::read(&source).unwrap();
    let other = dir.path().join("not-an-idml-name.data");
    std::fs::write(&other, &bytes).unwrap();
    for command in ["file.open", "file.openIdml"] {
        for format in [designcraft_engine::SaveFormat::Designcraft, designcraft_engine::SaveFormat::Idml] {
            let mut browser = Session::new();
            browser.prefs.save_format = format;
            let bytes_command = if command == "file.open" { "file.openBytes" } else { command };
            browser.execute(bytes_command, &json!({"base64":designcraft_engine::cmd::base64_encode(&bytes),"name":source})).unwrap();
            assert!(browser.doc().unwrap().path.is_none(), "a browser filename grants no native save destination");
            assert!(browser.execute("file.save", &json!({})).is_err());
            let mut disk = Session::new();
            disk.prefs.save_format = format;
            disk.execute(command, &json!({"path":other})).unwrap();
            assert!(disk.doc().unwrap().path.is_none(), "an imported non-IDML filename must not become the save destination");
            assert!(disk.execute("file.save", &json!({})).is_err());
        }
    }
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    assert_eq!(std::fs::read(&other).unwrap(), bytes);
}

#[test]
fn recovered_documents_keep_recovery_and_offer_a_working_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.designcraft");
    seed(&path);
    let recovery = dir.path().join("recovery");
    let mut crashed = open(&path);
    edit(&mut crashed, "Recovered unsaved edit");
    crashed.execute("file.recovery.save", &json!({"dir":recovery})).unwrap();
    let mut recovered = Session::new();
    recovered.execute("file.recovery.open", &json!({"dir":recovery})).unwrap();
    let checkpoint = recovery.join(format!("{}.designcraft", recovered.doc().unwrap().uid));
    let checkpoint_bytes = std::fs::read(&checkpoint).unwrap();
    let mut other = open(&path);
    edit(&mut other, "Newer disk writer");
    other.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    let error = recovered.execute("file.save", &json!({})).unwrap_err().to_string();
    assert!(error.contains("onDiskChanged") && error.contains("Save As"), "{error}");
    assert_eq!(std::fs::read(&checkpoint).unwrap(), checkpoint_bytes);
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    assert!(recovered.doc().unwrap().is_dirty());
    recovered.execute("file.saveAs", &json!({"path":dir.path().join("recovered.designcraft")})).unwrap();
    assert!(!recovered.doc().unwrap().is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), disk);
}

#[test]
fn a_recovered_document_can_save_over_its_unchanged_original() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.designcraft");
    seed(&path);
    let backup = dir.path().join("recovery");
    let mut crashed = open(&path);
    edit(&mut crashed, "Recovered edit");
    crashed.execute("file.recovery.save", &json!({"dir":backup})).unwrap();
    let mut recovered = Session::new();
    let listing = recovered.execute("file.recovery.list", &json!({"dir":backup})).unwrap();
    assert_eq!(listing.as_array().unwrap().len(), 1);
    assert!(listing[0].get("diskVersion").is_none(), "the on-disk fingerprint stays internal");
    recovered.execute("file.recovery.open", &json!({"dir":backup})).unwrap();
    assert!(recovered.doc().unwrap().is_dirty());
    recovered.execute("file.save", &json!({})).unwrap();
    assert!(!recovered.doc().unwrap().is_dirty());
    assert_eq!(open(&path).doc().unwrap().doc, recovered.doc().unwrap().doc);
}

#[test]
fn a_recovered_document_requires_the_baseline_for_its_exact_checkpoint() {
    for legacy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.designcraft");
        seed(&path);
        let disk = std::fs::read(&path).unwrap();
        let backup = dir.path().join("recovery");
        let mut crashed = open(&path);
        edit(&mut crashed, "Recovered edit");
        crashed.execute("file.recovery.save", &json!({"dir":backup})).unwrap();
        let uid = crashed.doc().unwrap().uid;
        if legacy {
            let sidecar = backup.join(format!("{uid}.json"));
            let mut metadata: serde_json::Value = serde_json::from_slice(&std::fs::read(&sidecar).unwrap()).unwrap();
            metadata.as_object_mut().unwrap().remove("diskVersion");
            std::fs::write(sidecar, serde_json::to_vec(&metadata).unwrap()).unwrap();
        } else {
            edit(&mut crashed, "Replacement recovery bytes with stale metadata");
            let bytes = designcraft_format::save(crashed.doc().unwrap().doc.as_ref()).unwrap();
            std::fs::write(backup.join(format!("{uid}.designcraft")), bytes).unwrap();
        }
        let mut recovered = Session::new();
        recovered.execute("file.recovery.open", &json!({"dir":backup})).unwrap();
        let error = recovered.execute("file.save", &json!({})).unwrap_err().to_string();
        assert!(error.contains("diskVersionUnavailable"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), disk);
        assert!(recovered.doc().unwrap().is_dirty());
    }
}

#[test]
fn an_existing_alias_cannot_copy_over_a_stale_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.designcraft");
    let alias = dir.path().join("alias.designcraft");
    seed(&path);
    let mut stale = open(&path);
    let mut other = open(&path);
    edit(&mut other, "New external revision");
    other.execute("file.save", &json!({})).unwrap();
    std::fs::hard_link(&path, &alias).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    edit(&mut stale, "Stale change");
    let error = stale.execute("file.saveACopy", &json!({"path":alias})).unwrap_err().to_string();
    assert!(error.contains("onDiskChanged"), "{error}");
    assert_eq!(std::fs::read(&alias).unwrap(), bytes);
    assert!(stale.doc().unwrap().is_dirty());
}

#[test]
fn a_copy_that_replaces_a_hard_link_keeps_the_original_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.designcraft");
    let alias = dir.path().join("alias.designcraft");
    seed(&path);
    std::fs::hard_link(&path, &alias).unwrap();
    let original = std::fs::read(&path).unwrap();
    let mut s = open(&path);
    edit(&mut s, "Copied edit");
    s.execute("file.saveACopy", &json!({"path":alias})).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_ne!(std::fs::read(&alias).unwrap(), original);
    assert!(s.doc().unwrap().is_dirty());
    s.execute("file.save", &json!({})).unwrap();
}

#[test]
fn a_successful_own_file_copy_updates_only_disk_tracking() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.designcraft");
    seed(&path);
    let mut s = open(&path);
    edit(&mut s, "Saved copy while still dirty");
    let saved = s.doc().unwrap().saved_doc.clone();
    let revision = s.doc().unwrap().saved_revision;
    s.execute("file.saveACopy", &json!({"path":path})).unwrap();
    assert!(s.doc().unwrap().is_dirty());
    assert!(Arc::ptr_eq(&s.doc().unwrap().saved_doc, &saved));
    assert_eq!(s.doc().unwrap().saved_revision, revision);
    s.execute("file.save", &json!({})).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
}

#[test]
fn an_own_idml_export_preserves_external_changes_and_unsaved_work() {
    for keep_path in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.idml");
        seed(&path);
        let mut stale = Session::new();
        if keep_path {
            stale.prefs.save_format = designcraft_engine::SaveFormat::Idml;
        }
        stale.execute("file.open", &json!({"path":path})).unwrap();
        assert_eq!(stale.doc().unwrap().path.is_some(), keep_path);
        let mut writer = Session::new();
        writer.prefs.save_format = designcraft_engine::SaveFormat::Idml;
        writer.execute("file.open", &json!({"path":path})).unwrap();
        edit(&mut writer, "Another writer's IDML");
        writer.execute("file.save", &json!({})).unwrap();
        let disk = std::fs::read(&path).unwrap();
        edit(&mut stale, "Unsaved export");
        let doc = stale.doc().unwrap().doc.clone();
        let saved = stale.doc().unwrap().saved_doc.clone();
        let revision = stale.doc().unwrap().revision;
        let saved_revision = stale.doc().unwrap().saved_revision;
        let history = stale.doc().unwrap().history.undo.len();
        for target in [path.clone(), dir.path().join(".").join("shared.idml")] {
            let error = stale.execute("file.exportIdml", &json!({"path":target})).unwrap_err().to_string();
            assert!(error.contains("onDiskChanged"), "{error}");
            assert_eq!(std::fs::read(&path).unwrap(), disk);
        }
        // A genuinely different export target keeps its existing replacement behavior.
        let rescue = dir.path().join("rescue.idml");
        std::fs::write(&rescue, b"old export").unwrap();
        stale.execute("file.exportIdml", &json!({"path":rescue})).unwrap();
        assert!(designcraft_idml::is_idml(&std::fs::read(&rescue).unwrap()));
        assert_eq!(std::fs::read(&path).unwrap(), disk);
        assert!(stale.doc().unwrap().is_dirty());
        assert!(Arc::ptr_eq(&stale.doc().unwrap().doc, &doc));
        assert!(Arc::ptr_eq(&stale.doc().unwrap().saved_doc, &saved));
        assert_eq!(stale.doc().unwrap().revision, revision);
        assert_eq!(stale.doc().unwrap().saved_revision, saved_revision);
        assert_eq!(stale.doc().unwrap().history.undo.len(), history);
    }
}

#[test]
fn an_own_idml_export_refreshes_only_the_disk_baseline() {
    for keep_path in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("own.idml");
        seed(&path);
        let mut s = Session::new();
        if keep_path {
            s.prefs.save_format = designcraft_engine::SaveFormat::Idml;
        }
        s.execute("file.open", &json!({"path":path})).unwrap();
        edit(&mut s, "Exported while dirty");
        let saved = s.doc().unwrap().saved_doc.clone();
        let revision = s.doc().unwrap().revision;
        let saved_revision = s.doc().unwrap().saved_revision;
        let history = s.doc().unwrap().history.undo.len();
        s.execute("file.exportIdml", &json!({"path":dir.path().join("other.idml")})).unwrap();
        s.execute("file.exportIdml", &json!({"path":dir.path().join(".").join("own.idml")})).unwrap();
        assert!(s.doc().unwrap().is_dirty());
        assert!(Arc::ptr_eq(&s.doc().unwrap().saved_doc, &saved));
        assert_eq!(s.doc().unwrap().revision, revision);
        assert_eq!(s.doc().unwrap().saved_revision, saved_revision);
        assert_eq!(s.doc().unwrap().history.undo.len(), history);
        if keep_path {
            s.execute("file.save", &json!({})).unwrap();
        } else {
            s.execute("file.saveAs", &json!({"path":path})).unwrap();
        }
        assert!(!s.doc().unwrap().is_dirty());
        s.execute("file.save", &json!({})).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn symbolic_link_save_aliases_keep_the_link_and_external_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.designcraft");
    let alias = dir.path().join("alias.designcraft");
    seed(&path);
    std::os::unix::fs::symlink("original.designcraft", &alias).unwrap();
    let mut stale = open(&path);
    let mut writer = open(&alias);
    edit(&mut writer, "Changed through a symbolic link");
    writer.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    edit(&mut stale, "Keep this edit");
    assert!(stale.execute("file.saveAs", &json!({"path":alias})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    assert_eq!(std::fs::read_link(&alias).unwrap(), std::path::PathBuf::from("original.designcraft"));
    let mut through_alias = open(&alias);
    edit(&mut through_alias, "Keep the aliased document");
    std::fs::remove_file(&path).unwrap();
    assert!(stale.execute("file.saveAs", &json!({"path":alias})).is_err(), "the writer follows this dangling link, so identity checking must too");
    assert!(!path.exists());
    assert_eq!(std::fs::read_link(&alias).unwrap(), std::path::PathBuf::from("original.designcraft"));
    std::fs::remove_file(&alias).unwrap();
    let other_case = dir.path().join("ORIGINAL.designcraft");
    #[cfg(target_os = "macos")]
    {
        assert!(through_alias.execute("file.saveAs", &json!({"path":other_case})).is_err(), "the recorded target survives removal of its link");
        assert!(!other_case.exists());
    }
    #[cfg(not(target_os = "macos"))]
    {
        through_alias.execute("file.saveAs", &json!({"path":other_case})).unwrap();
        assert!(other_case.exists(), "a distinct case-sensitive target keeps the Save As policy");
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a_deleted_case_equivalent_file_is_not_recreated_by_save_as() {
    for (name, other_case) in [
        ("CaseName.designcraft", "casename.designcraft"),
        ("Résumé.designcraft", "RÉSUMÉ.designcraft"),
        ("Re\u{301}sume\u{301}.designcraft", "RÉSUMÉ.designcraft"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join(name);
        let alias = dir.path().join(other_case);
        seed(&original);
        let before = std::fs::read(&original).unwrap();
        if std::fs::canonicalize(&alias).ok() != Some(std::fs::canonicalize(&original).unwrap()) {
            // Where existing differently-cased names are genuinely distinct, Save As keeps
            // its replacement policy. Only the both-absent case is ambiguous below.
            let mut separate = open(&original);
            edit(&mut separate, "A genuinely different case-sensitive target");
            separate.execute("file.saveAs", &json!({"path":alias})).unwrap();
            assert_eq!(std::fs::read(&original).unwrap(), before);
            std::fs::remove_file(&alias).unwrap();
        }
        let mut stale = open(&original);
        edit(&mut stale, "Keep this unsaved edit");
        std::fs::remove_file(&original).unwrap();
        assert!(
            stale.execute("file.saveAs", &json!({"path":alias})).is_err(),
            "a case-only absent name cannot prove this is a different destination"
        );
        assert!(!original.exists() && !alias.exists());
        assert!(stale.doc().unwrap().is_dirty());
    }
}

#[test]
fn a_missing_save_parent_reports_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let error = s.execute("file.saveAs", &json!({"path":dir.path().join("missing").join("new.designcraft")})).unwrap_err();
    assert!(error.to_string().contains("folder"), "{error}");
    assert!(!dir.path().join("missing").exists());
}

#[test]
fn unavailable_verification_does_not_claim_changed_contents_or_offer_revert() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("removed.designcraft");
    seed(&path);
    let mut s = open(&path);
    edit(&mut s, "Keep the edit");
    std::fs::remove_file(&path).unwrap();
    let error = s.execute("file.save", &json!({})).unwrap_err().to_string();
    assert!(error.contains("diskVersionUnavailable"), "{error}");
    assert!(!error.contains("onDiskChanged") && !error.contains("Revert"), "{error}");
    assert!(s.doc().unwrap().is_dirty());
    assert!(!path.exists());
}

/// Bytes that start as an InDesign file does.
fn indesign() -> Vec<u8> {
    let mut bytes = craft_indd::SIGNATURE.to_vec();
    bytes.resize(4096, 0);
    bytes
}

fn names(folder: &std::path::Path) -> std::collections::BTreeSet<std::ffi::OsString> {
    std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name()).collect()
}

#[test]
fn no_alias_of_an_indesign_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("work");
    std::fs::create_dir(&folder).unwrap();
    let source = folder.join("Brochure.indd");
    std::fs::write(&source, indesign()).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    edit(&mut s, "Converted");

    let mut aliases = vec![source.clone(), folder.join("..").join("work").join("Brochure.indd")];
    let hard = folder.join("hard.indd");
    std::fs::hard_link(&source, &hard).unwrap();
    aliases.push(hard);
    // Only where the file system ignores case.
    let upper = folder.join("BROCHURE.INDD");
    if upper.exists() {
        aliases.push(upper);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = folder.join("link.indd");
        symlink(&source, &link).unwrap();
        aliases.push(link);
        let linked = dir.path().join("linked");
        symlink(&folder, &linked).unwrap();
        aliases.push(linked.join("Brochure.indd"));
        // Relative to the current folder: up to the root, then down.
        let normal = |p: std::path::PathBuf| {
            p.components().filter(|c| matches!(c, std::path::Component::Normal(_))).map(|c| c.as_os_str().to_owned()).collect::<Vec<_>>()
        };
        let mut relative = std::path::PathBuf::new();
        for _ in normal(std::env::current_dir().unwrap().canonicalize().unwrap()) {
            relative.push("..");
        }
        relative.extend(normal(source.canonicalize().unwrap()));
        assert!(relative.is_relative() && relative.exists());
        aliases.push(relative);
    }
    let refused = |s: &mut Session, path: &std::path::Path| {
        let before = (names(dir.path()), names(&folder));
        let e = s.execute("file.exportIdml", &json!({"path":path})).expect_err("an InDesign file must not be replaced").to_string();
        assert!(e.contains("InDesign document"), "{}: {e}", path.display());
        assert_eq!(std::fs::read(path).unwrap(), indesign(), "{}", path.display());
        assert_eq!((names(dir.path()), names(&folder)), before, "{}: nothing staged is left", path.display());
    };
    for alias in &aliases {
        refused(&mut s, alias);
        assert_eq!(std::fs::read(&source).unwrap(), indesign());
    }
    let moved = folder.join("Moved.indd");
    std::fs::rename(&source, &moved).unwrap();
    refused(&mut s, &moved);
}

#[test]
fn saves_and_other_exports_refuse_an_indesign_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("own.designcraft");
    seed(&path);
    let mut s = open(&path);
    edit(&mut s, "Unsaved");
    let own = s.doc().unwrap().path.clone();
    let cases = [
        ("file.exportPdf", "Brochure.indd"),
        ("file.exportText", "Brochure.indd"),
        ("file.exportPng", "Brochure.indd"),
        // An InDesign file under a name the document can be saved as.
        ("file.saveAs", "Brochure.idml"),
        ("file.saveACopy", "Brochure.idml"),
    ];
    for (command, name) in cases {
        let target = dir.path().join(name);
        std::fs::write(&target, indesign()).unwrap();
        let e = s.execute(command, &json!({"path":target})).expect_err(command).to_string();
        assert!(e.contains("InDesign document"), "{command}: {e}");
        assert_eq!(std::fs::read(&target).unwrap(), indesign(), "{command}");
        assert_eq!(s.doc().unwrap().path, own, "{command}");
        assert!(s.doc().unwrap().is_dirty(), "{command}");
    }
}
