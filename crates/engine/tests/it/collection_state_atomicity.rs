use designcraft_engine::Session;
use serde_json::json;

fn library_failure(command: &str) {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("library");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("items.dclib");
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap();
    s.execute("library.new", &json!({"path": file})).unwrap();
    s.execute("library.add", &json!({"name": "Keep"})).unwrap();
    let before = serde_json::to_value(&s.library).unwrap();
    let path = s.library.as_ref().unwrap().path.clone();
    let journal = s.journal.clone();
    let original_bytes = std::fs::read(&file).unwrap();
    let kept = temp.path().join("kept-library");
    std::fs::rename(&folder, &kept).unwrap();

    assert!(s.execute(command, &json!({"name": "New", "index": 0})).is_err());

    assert_eq!(before, serde_json::to_value(&s.library).unwrap(), "a failed library write must retain its original items");
    assert_eq!(path, s.library.as_ref().unwrap().path);
    assert_eq!(journal, s.journal);
    assert_eq!(original_bytes, std::fs::read(kept.join("items.dclib")).unwrap());
}

#[test]
fn failed_library_add_keeps_existing_items() {
    library_failure("library.add");
}

#[test]
fn failed_library_remove_keeps_existing_items() {
    library_failure("library.remove");
}

/// A book change waits for Save Book; when the save fails, the session keeps the change, unsaved, and the file keeps
/// what it held.
fn book_save_failure(command: &str) {
    let temp = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    let mut chapters = Vec::new();
    for i in 0..3 {
        s.execute("file.new", &json!({})).unwrap();
        let path = temp.path().join(format!("chapter-{i}.designcraft"));
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        chapters.push(path);
    }
    let folder = temp.path().join("book");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("chapters.dcbook");
    s.execute("book.new", &json!({"path": file})).unwrap();
    s.execute("book.add", &json!({"path": chapters[0]})).unwrap();
    s.execute("book.add", &json!({"path": chapters[1]})).unwrap();
    s.execute("book.styleSource", &json!({"index": 1})).unwrap();
    s.execute("book.save", &json!({})).unwrap();
    let path = s.book.as_ref().unwrap().path.clone();
    let original_bytes = std::fs::read(&file).unwrap();
    let kept = temp.path().join("kept-book");
    std::fs::rename(&folder, &kept).unwrap();
    let params = if command == "book.add" { json!({"path": chapters[2]}) } else { json!({"index": 0}) };
    s.execute(command, &params).unwrap();
    let changed = serde_json::to_value(&s.book).unwrap();
    let journal = s.journal.clone();

    assert!(s.execute("book.save", &json!({})).is_err());

    assert_eq!(changed, serde_json::to_value(&s.book).unwrap(), "a failed save keeps the session's chapter list and style source");
    assert!(s.book.as_ref().unwrap().modified, "and they stay unsaved");
    assert_eq!(path, s.book.as_ref().unwrap().path);
    assert_eq!(journal, s.journal);
    assert_eq!(original_bytes, std::fs::read(kept.join("chapters.dcbook")).unwrap());
}

#[test]
fn a_failed_save_keeps_an_added_chapter_unsaved() {
    book_save_failure("book.add");
}

#[test]
fn a_failed_save_keeps_a_removal_unsaved() {
    book_save_failure("book.remove");
}

#[test]
fn a_failed_save_keeps_a_style_source_change_unsaved() {
    book_save_failure("book.styleSource");
}
