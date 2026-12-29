use std::path::{Path, PathBuf};

use crate::Session;
use serde_json::json;

fn write_document(s: &mut Session, path: &Path, pages: u32) -> crate::Result<()> {
    s.execute("file.new", &json!({"pages": pages}))?;
    s.execute("file.saveAs", &json!({"path": path}))?;
    s.execute("file.close", &json!({}))?;
    Ok(())
}

/// A book of the named documents, each `pages` long, in `dir`.
fn book_of(dir: &Path, documents: &[(&str, u32)]) -> crate::Result<Session> {
    let mut s = Session::new();
    let paths: Vec<PathBuf> = documents.iter().map(|(name, _)| dir.join(name)).collect();
    for (path, (_, pages)) in paths.iter().zip(documents) {
        write_document(&mut s, path, *pages)?;
    }
    s.execute("book.new", &json!({"path": dir.join("book.dcbook")}))?;
    s.execute("book.add", &json!({"paths": paths}))?;
    Ok(s)
}

#[test]
fn a_missing_document_blocks_numbering_and_every_later_expected_page() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n);
    let mut s = book_of(dir.path(), &[("a.designcraft", 2), ("b.designcraft", 3), ("c.designcraft", 1)]).unwrap();
    std::fs::remove_file(p("b.designcraft")).unwrap();

    let list = s.execute("book.list", &json!({})).unwrap();
    let docs = list["documents"].as_array().unwrap();
    assert_eq!(docs[1]["status"], "missing", "{list}");
    assert!(docs[1]["pages"].is_null(), "{list}");
    assert!(!docs[0]["expectedFirstPage"].is_null(), "{list}");
    assert!(docs[1..].iter().all(|d| d["expectedFirstPage"].is_null()), "{list}");
    assert_eq!(list["blockedBy"], 1);

    let modified = |n: &str| std::fs::metadata(p(n)).unwrap().modified().unwrap();
    let before = (modified("a.designcraft"), modified("c.designcraft"));
    s.book_members.clear();
    let (result, seen) = crate::io::touched(|| s.execute("book.paginate", &json!({})));
    let e = result.unwrap_err().to_string();
    assert!(e.contains("b.designcraft"), "{e}");
    // The refusal asks only the file system: the available document before the missing one is not read.
    assert_eq!(seen.iter().filter(|path| path.ends_with("a.designcraft")).count(), 1, "{seen:?}");
    assert_eq!((modified("a.designcraft"), modified("c.designcraft")), before, "no chapter was written");
}

#[test]
fn listing_again_does_not_read_an_unchanged_document() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.designcraft");
    let mut s = book_of(dir.path(), &[("a.designcraft", 2), ("b.designcraft", 1)]).unwrap();
    let (first, seen_first) = crate::io::touched(|| s.execute("book.list", &json!({})).unwrap());

    // Other bytes of the same length and modified time: only a read would notice them.
    let meta = std::fs::metadata(&a).unwrap();
    std::fs::write(&a, vec![b'x'; usize::try_from(meta.len()).unwrap()]).unwrap();
    std::fs::File::options().write(true).open(&a).unwrap().set_modified(meta.modified().unwrap()).unwrap();
    let (second, seen_second) = crate::io::touched(|| s.execute("book.list", &json!({})).unwrap());
    assert_eq!(second["documents"], first["documents"], "the unchanged document was not read again");
    let visits = |seen: &[PathBuf]| seen.iter().filter(|path| path.ends_with("a.designcraft")).count();
    assert!(visits(&seen_second) < visits(&seen_first), "first: {seen_first:?}; second: {seen_second:?}");

    // A changed length is read again.
    std::fs::write(&a, b"x").unwrap();
    assert_eq!(s.execute("book.list", &json!({})).unwrap()["documents"][0]["status"], "unreadable");
}

#[test]
fn replacing_the_style_source_keeps_its_place_and_role() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = book_of(dir.path(), &[("a.designcraft", 1), ("b.designcraft", 1), ("c.designcraft", 1)]).unwrap();
    write_document(&mut s, &dir.path().join("d.designcraft"), 2).unwrap();
    s.execute("book.styleSource", &json!({"index": 1})).unwrap();
    assert!(!s.book.as_ref().unwrap().numbering_needs_update);

    let r = s.execute("book.replace", &json!({"index": 1, "path": dir.path().join("d.designcraft")})).unwrap();
    assert_eq!(r["replaced"], true);
    let b = s.book.as_ref().unwrap();
    assert_eq!(b.documents.len(), 3, "{:?}", b.documents);
    assert!(b.documents[1].ends_with("d.designcraft"), "{:?}", b.documents);
    assert_eq!(b.style_source, 1);
    assert!(b.numbering_needs_update);
}

#[test]
fn the_selection_follows_its_documents_through_move_and_remove() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.dcbook");
    std::fs::write(&path, serde_json::to_vec(&json!({"documents": ["A", "B", "C", "D"]})).unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("book.open", &json!({"path": path})).unwrap();
    let selected = |s: &Session| {
        let b = s.book.as_ref().unwrap();
        assert!(b.selection.iter().all(|&i| i < b.documents.len()), "{b:?}");
        b.selection.iter().map(|&i| b.documents[i].clone()).collect::<Vec<_>>()
    };

    s.execute("book.select", &json!({"documents": [2]})).unwrap();
    s.execute("book.move", &json!({"from": 2, "to": 0})).unwrap();
    assert_eq!(selected(&s), ["C"]);
    s.execute("book.select", &json!({"documents": [3], "mode": "add"})).unwrap();
    assert_eq!(selected(&s), ["C", "D"]);
    s.execute("book.remove", &json!({"documents": [1, 2]})).unwrap();
    assert_eq!(selected(&s), ["C", "D"]);
    assert!(s.execute("book.remove", &json!({"documents": null})).is_err(), "an explicit null removes nothing");
    s.execute("book.remove", &json!({"index": 1})).unwrap();
    assert_eq!(selected(&s), ["C"]);
}

#[test]
fn an_idml_document_is_added_only_as_a_converted_copy() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n);
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let idml = s.execute("file.exportIdml", &json!({})).unwrap();
    std::fs::write(p("source.idml"), crate::cmd::base64_decode(idml["base64"].as_str().unwrap())).unwrap();
    // Two documents stay open, the first active, as the user left them.
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let active = s.active().unwrap().uid;
    s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
    let (manifest, source) = (std::fs::read(p("book.dcbook")).unwrap(), std::fs::read(p("source.idml")).unwrap());

    let e = s.execute("book.add", &json!({"path": p("source.idml")})).unwrap_err().to_string();
    assert!(e.contains("convertTo"), "{e}");
    assert_eq!(std::fs::read(p("book.dcbook")).unwrap(), manifest, "the refused add changed nothing");
    assert!(s.book.as_ref().unwrap().documents.is_empty());

    let r = s.execute("book.add", &json!({"path": p("source.idml"), "convertTo": p("converted.designcraft")})).unwrap();
    let converted = r["convertedTo"].as_str().unwrap().to_string();
    assert_eq!(s.book.as_ref().unwrap().documents, std::slice::from_ref(&converted));
    assert!(crate::cmd::file::is_document(&std::fs::read(&converted).unwrap()), "a native document was added");
    assert_eq!(std::fs::read(p("source.idml")).unwrap(), source, "the source is never written");
    assert_eq!(s.documents().len(), 2, "the conversion closed the document it opened");
    assert_eq!(s.active().map(|d| d.uid), Some(active), "the document active before the conversion is active again");
    s.execute("book.paginate", &json!({})).unwrap();
}

/// A relative path given to `book.add` names a file in the working folder; the book keeps naming that file, not one
/// beside the book.
#[test]
fn a_relative_path_names_the_file_in_the_working_folder() {
    let cwd = std::env::current_dir().unwrap();
    let here = tempfile::tempdir_in(&cwd).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    write_document(&mut s, &here.path().join("a.designcraft"), 2).unwrap();
    let relative = here.path().strip_prefix(&cwd).unwrap().join("a.designcraft");
    s.execute("book.new", &json!({"path": elsewhere.path().join("book.dcbook")})).unwrap();
    s.execute("book.add", &json!({"path": relative})).unwrap();
    let list = s.execute("book.list", &json!({})).unwrap();
    assert_eq!(list["documents"][0]["status"], "available", "{list}");
}
