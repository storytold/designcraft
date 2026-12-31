use super::{CHANGED_ON_DISK, changed_on_disk, chapter, load, manifest_digest};
use crate::{EngineError, Session};
use serde_json::{Value, json};

fn read_json(path: &std::path::Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[test]
fn a_rewrite_keeps_the_keys_a_later_build_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("later.dcbook");
    let manifest =
        json!({"documents": ["a.designcraft", "b.designcraft"], "cover": {"page": 3}, "syncOptions": {"swatches": false, "parentPages": true}});
    std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("book.open", &json!({"path": path})).unwrap();
    s.execute("book.styleSource", &json!({"index": 1})).unwrap();
    s.execute("book.save", &json!({})).unwrap();
    let saved = read_json(&path).unwrap();
    assert_ne!(saved["styleSource"], manifest["styleSource"], "the manifest was rewritten");
    assert_eq!(saved["cover"], manifest["cover"]);
    assert_eq!(saved["syncOptions"]["parentPages"], manifest["syncOptions"]["parentPages"]);
    assert_eq!(saved["syncOptions"]["swatches"], manifest["syncOptions"]["swatches"]);
}

#[test]
fn save_book_refuses_a_book_file_another_session_saved_until_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    let doc = designcraft_doc::Document::new(&Default::default());
    std::fs::write(p("a.designcraft"), designcraft_format::save(&doc).unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
    let mut other = Session::new();
    other.execute("book.open", &json!({"path": p("book.dcbook")})).unwrap();
    other.execute("book.add", &json!({"path": p("a.designcraft")})).unwrap();
    other.execute("book.save", &json!({})).unwrap();
    let theirs = std::fs::read(p("book.dcbook")).unwrap();

    s.execute("book.syncOptions", &json!({"swatches": false})).unwrap();
    assert_eq!(std::fs::read(p("book.dcbook")).unwrap(), theirs, "a book change stays in this session");
    let e = s.execute("book.save", &json!({})).unwrap_err().to_string();
    assert!(e.contains("changed on disk") && e.contains("overwrite"), "{e}");
    assert_eq!(std::fs::read(p("book.dcbook")).unwrap(), theirs, "the other session's manifest is kept");
    assert!(s.book.as_ref().unwrap().modified, "the refused save leaves the change unsaved");
    // Save As onto the book's own file is a save: its overwrite agrees only to replace an existing file.
    let e = s.execute("book.saveAs", &json!({"path": p("book.dcbook"), "overwrite": true})).unwrap_err().to_string();
    assert!(e.contains("changed on disk"), "{e}");
    assert_eq!(std::fs::read(p("book.dcbook")).unwrap(), theirs, "Save As onto the book's own file keeps the other session's manifest");

    s.execute("book.save", &json!({"overwrite": true})).unwrap();
    let saved = read_json(dir.path().join("book.dcbook").as_path()).unwrap();
    assert_eq!(saved["documents"], json!([]), "this session's book replaced it");
    assert_eq!(saved["syncOptions"]["swatches"], json!(false));
    assert!(!s.book.as_ref().unwrap().modified);
}

#[test]
fn an_overwrite_with_replaces_covers_only_the_version_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.dcbook");
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": path})).unwrap();
    s.execute("book.syncOptions", &json!({"swatches": false})).unwrap();
    let theirs = |n: u32| serde_json::to_vec(&json!({"documents": [format!("{n}.designcraft")]})).unwrap();
    let digest = |s: &Session| manifest_digest(s.book.as_ref().unwrap()).unwrap();

    std::fs::write(&path, theirs(1)).unwrap();
    let first = digest(&s).unwrap();
    let not_hex = "z".repeat(64);
    for bad in [json!(null), json!(true), json!(""), json!(first[1..]), json!(not_hex)] {
        let e = s.execute("book.save", &json!({"overwrite": true, "replaces": bad})).unwrap_err().to_string();
        assert!(e.contains("replaces") && !e.contains(CHANGED_ON_DISK), "{bad}: {e}");
    }
    let e = s.execute("book.save", &json!({"replaces": first})).unwrap_err().to_string();
    assert!(e.contains("overwrite") && !e.contains(CHANGED_ON_DISK), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), theirs(1), "a `replaces` that can't be used replaces nothing");

    std::fs::write(&path, theirs(2)).unwrap();
    let e = s.execute("book.save", &json!({"overwrite": true, "replaces": first})).unwrap_err().to_string();
    assert!(changed_on_disk(&e) && !e.contains("overwrite"), "a caller that named a version is told to name the new one: {e}");
    assert_eq!(std::fs::read(&path).unwrap(), theirs(2), "the version nobody agreed to replace is kept");
    assert!(s.book.as_ref().unwrap().modified);

    let second = digest(&s).unwrap().to_uppercase();
    s.execute("book.save", &json!({"overwrite": true, "replaces": second})).unwrap();
    assert_eq!(read_json(&path).unwrap()["syncOptions"]["swatches"], json!(false), "the agreed version is replaced");
    s.execute("book.save", &json!({})).unwrap();

    // The version this session knows is its own to replace, whatever the caller named.
    s.execute("book.save", &json!({"overwrite": true, "replaces": first})).unwrap();

    // Deleted since the caller agreed: written again.
    std::fs::write(&path, theirs(3)).unwrap();
    let third = digest(&s).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(digest(&s), None);
    s.execute("book.save", &json!({"overwrite": true, "replaces": third})).unwrap();
    assert_eq!(read_json(&path).unwrap()["syncOptions"]["swatches"], json!(false));
}

#[test]
fn a_book_change_waits_for_save_book_and_close_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    let doc = designcraft_doc::Document::new(&Default::default());
    std::fs::write(p("a.designcraft"), designcraft_format::save(&doc).unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
    let created = std::fs::read(p("book.dcbook")).unwrap();

    s.execute("book.add", &json!({"path": p("a.designcraft")})).unwrap();
    assert_eq!(std::fs::read(p("book.dcbook")).unwrap(), created, "the add is not on disk before Save Book");
    assert_eq!(s.execute("book.list", &json!({})).unwrap()["modified"], json!(true));
    for command in ["book.close", "book.open", "book.new"] {
        let params = if command == "book.close" { json!({}) } else { json!({"path": p("other.dcbook")}) };
        let e = s.execute(command, &params).unwrap_err().to_string();
        assert!(e.contains("unsaved changes"), "{command}: {e}");
    }
    assert!(s.book.as_ref().is_some_and(|b| !b.documents.is_empty()), "a refused close keeps the book and its change");

    s.execute("book.save", &json!({})).unwrap();
    assert_ne!(std::fs::read(p("book.dcbook")).unwrap(), created, "Save Book writes the add");
    let saved = std::fs::read(p("book.dcbook")).unwrap();
    s.execute("book.remove", &json!({"index": 0})).unwrap();
    s.execute("book.close", &json!({"discard": true})).unwrap();
    assert!(s.book.is_none());
    assert_eq!(std::fs::read(p("book.dcbook")).unwrap(), saved, "a discarded change is never written");
}

#[test]
fn save_as_into_a_subfolder_keeps_every_document_and_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    for file in [dir.path().join("beside.designcraft"), sub.join("inside.designcraft"), dir.path().join("absolute.designcraft")] {
        std::fs::write(file, b"").unwrap();
    }
    let path = dir.path().join("book.dcbook");
    let absolute = dir.path().join("absolute.designcraft").to_string_lossy().into_owned();
    std::fs::write(&path, serde_json::to_vec(&json!({"documents": ["beside.designcraft", "sub/inside.designcraft", absolute]})).unwrap()).unwrap();
    let old = std::fs::read(&path).unwrap();
    let mut s = Session::new();
    s.execute("book.open", &json!({"path": path})).unwrap();
    let files = |s: &Session| -> Vec<std::path::PathBuf> {
        let b = s.book.as_ref().unwrap();
        b.documents.iter().map(|d| std::fs::canonicalize(chapter(b, d).unwrap()).unwrap()).collect()
    };
    let before = files(&s);

    let moved = sub.join("moved.dcbook");
    s.execute("book.saveAs", &json!({"path": moved})).unwrap();
    assert_eq!(std::path::Path::new(&s.book.as_ref().unwrap().path), moved.as_path());
    assert_eq!(files(&s), before, "the session's book names the same files");
    let mut reopened = Session::new();
    reopened.execute("book.open", &json!({"path": moved})).unwrap();
    assert_eq!(files(&reopened), before, "the saved book names the same files");
    assert_eq!(std::fs::read(&path).unwrap(), old, "the old book file is untouched");
}

#[test]
fn synchronize_copies_only_the_kinds_turned_on() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    let mut s = Session::new();
    for (name, size, colour) in [("a.designcraft", 20, "#ff0000"), ("b.designcraft", 10, "#0000ff")] {
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Chapter Body", "chars": {"size": size}})).unwrap();
        s.execute("swatch.create", &json!({"name": "Brand", "color": colour})).unwrap();
        s.execute("file.saveAs", &json!({"path": p(name)})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
    }
    s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
    s.execute("book.add", &json!({"path": p("a.designcraft")})).unwrap();
    s.execute("book.add", &json!({"path": p("b.designcraft")})).unwrap();
    let before = load(&p("b.designcraft")).unwrap();

    s.execute("book.syncOptions", &json!({"swatches": false})).unwrap();
    let r = s.execute("book.syncStyles", &json!({})).unwrap();
    assert!(!r["categories"].as_array().unwrap().contains(&json!("swatches")), "{r}");
    let after = load(&p("b.designcraft")).unwrap();
    assert_eq!(after.swatch("Brand"), before.swatch("Brand"), "the swatch is not synchronized");
    let body = |d: &designcraft_doc::Document| serde_json::to_value(d.styles.para("Chapter Body")).unwrap();
    assert_ne!(body(&after), body(&before), "the paragraph style is");
}

/// Manifests come from other machines and builds: each opens with defaults or is refused, and later book commands
/// on what opened don't panic. More hostile manifests go in this list.
#[test]
fn a_hostile_manifest_opens_with_defaults_or_is_not_a_book() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hostile.dcbook");
    for manifest in [
        r#"{"documents": "a.designcraft"}"#,
        r#"{"documents": ["a.designcraft"], "styleSource": 18446744073709551615}"#,
        r#"{"documents": [], "styleSource": 1e300}"#,
        r#"{"syncOptions": "all"}"#,
    ] {
        std::fs::write(&path, manifest).unwrap();
        let mut s = Session::new();
        match s.execute("book.open", &json!({"path": path})) {
            Ok(_) => {
                for command in ["book.list", "book.syncStyles", "book.paginate", "book.save"] {
                    let r = s.execute(command, &json!({}));
                    assert!(!matches!(r, Err(EngineError::Internal(..))), "{manifest}: {command}: {r:?}");
                }
            }
            Err(e) => assert!(e.to_string().contains("not a book"), "{manifest}: {e}"),
        }
    }
}
