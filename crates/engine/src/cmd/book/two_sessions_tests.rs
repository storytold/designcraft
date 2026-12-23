//! Two sessions with the same book open: a command that writes the book's chapters goes by the book file this session
//! knows, and refuses once another session has saved it.

use super::{CHANGED_ON_DISK, NOT_UPDATED};
use crate::Session;
use crate::cmd::toc::book_tests::fixtures::{BookFixture, TestResult, chapter, toc_document};
use crate::file_access::{AutomationRoots, confine};
use designcraft_doc::Document;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
enum BookFile {
    Unchanged,
    /// Saved by another session, in another order.
    Changed,
    Deleted,
    /// Changed, then replaced by this session's Save Book.
    Replaced,
    /// Something this session can't compare: a folder in the file's place.
    Unreadable,
}

fn open(book: &Path) -> TestResult<Session> {
    let mut s = Session::new();
    s.execute("book.open", &json!({"path": book}))?;
    Ok(s)
}

/// Makes `link` a link to `file`; false where a test can't.
fn link(file: &Path, link: &Path) -> TestResult<bool> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(file, link)?;
    let _ = (file, link);
    Ok(cfg!(unix))
}

fn first_page(path: &Path) -> TestResult<u32> {
    Ok(designcraft_format::load(&std::fs::read(path)?)?.page_number(0))
}

fn contents(paths: &[PathBuf]) -> TestResult<Vec<Vec<u8>>> {
    paths.iter().map(|p| Ok(std::fs::read(p)?)).collect()
}

/// The session's book as Save Book would write it, and whether it has unsaved changes.
fn session_book(s: &Session) -> TestResult<(Value, bool)> {
    let b = s.book.as_ref().ok_or("no book")?;
    Ok((serde_json::to_value(b)?, b.modified))
}

#[test]
fn the_updating_commands_go_by_the_book_file_this_session_knows() -> TestResult {
    let root = tempfile::tempdir()?;
    // The last one updates the open contents document and writes the other chapters.
    for (command, contents_open) in [("book.paginate", false), ("book.syncStyles", false), ("book.refreshToc", false), ("toc.update", true)] {
        for state in [BookFile::Unchanged, BookFile::Changed, BookFile::Deleted, BookFile::Replaced, BookFile::Unreadable] {
            let case = format!("{command}-{state:?}");
            let docs = vec![("toc", toc_document(160.0, 140.0, true, "\t")), ("head", chapter("Head", 4, 1)?), ("tail", chapter("Tail", 3, 1)?)];
            let mut f = BookFixture::new(root.path(), &case, docs)?;
            if !contents_open {
                f.s.execute("file.close", &json!({}))?;
            }
            let book = f.dir.join("test.dcbook");
            let chapters = ["toc", "head", "tail"].map(|n| f.dir.join(format!("{n}.designcraft")));
            // This session: head, tail, toc, not saved. The other one: tail, toc, head.
            f.s.execute("book.move", &json!({"from": 0, "to": 2}))?;
            match state {
                BookFile::Unchanged => {}
                BookFile::Changed | BookFile::Replaced => {
                    let mut other = open(&book)?;
                    other.execute("book.move", &json!({"from": 2, "to": 0}))?;
                    other.execute("book.save", &json!({}))?;
                    if state == BookFile::Replaced {
                        f.s.execute("book.save", &json!({"overwrite": true}))?;
                    }
                }
                BookFile::Deleted => std::fs::remove_file(&book)?,
                BookFile::Unreadable => {
                    std::fs::remove_file(&book)?;
                    std::fs::create_dir(&book)?;
                }
            }
            let (before, book_before, session_before) = (contents(&chapters)?, std::fs::read(&book).ok(), session_book(&f.s)?);
            let open_before: Option<Arc<Document>> = f.s.active().map(|st| st.doc.clone());

            let result = f.s.execute(command, &json!({}));

            assert_eq!(std::fs::read(&book).ok(), book_before, "{case}: only Save Book writes the book file");
            if matches!(state, BookFile::Changed | BookFile::Unreadable) {
                let e = result.err().ok_or_else(|| format!("{case}: not refused"))?.to_string();
                assert!(e.contains(NOT_UPDATED), "{case}: {e}");
                assert_eq!(e.contains(CHANGED_ON_DISK), state == BookFile::Changed, "{case}: {e}");
                assert!(contents(&chapters)? == before, "{case}: a chapter was written");
                assert_eq!(session_book(&f.s)?, session_before, "{case}: the session's book changed");
                let same = match (&open_before, f.s.active()) {
                    (Some(old), Some(st)) => Arc::ptr_eq(old, &st.doc),
                    (old, now) => old.is_none() && now.is_none(),
                };
                assert!(same, "{case}: the open document changed");
                if state == BookFile::Unreadable {
                    assert!(e.contains("not a regular file") && e.contains("book.saveAs"), "{case}: {e}");
                    f.s.execute("book.saveAs", &json!({"path": f.dir.join("again.dcbook")}))?;
                    f.s.execute(command, &json!({})).map_err(|e| format!("{case}, after book.saveAs: {e}"))?;
                }
                continue;
            }
            let result = result.map_err(|e| format!("{case}: {e}"))?;
            assert!(std::fs::read(&chapters[1])? != before[1], "{case}: nothing was written");
            if command == "book.refreshToc" || contents_open {
                assert_eq!(result.get("bookTocWarning").is_some(), state == BookFile::Deleted, "{case}: {result}");
                assert_eq!(result["fresh"], !contents_open && state != BookFile::Deleted, "{case}: {result}");
            }
            if command == "book.refreshToc" {
                f.s.execute("book.save", &json!({}))?;
                assert_eq!(f.s.execute("book.tocFreshness", &json!({}))?["fresh"], true, "{case}: recorded once the book is saved");
            }
            if command != "book.syncStyles" {
                assert!(first_page(&chapters[1])? < first_page(&chapters[2])?, "{case}: numbered in this session's order");
                assert_eq!(first_page(&chapters[1])?, 1, "{case}: numbered in this session's order");
            }
        }
    }
    Ok(())
}

/// The open contents document updated while the book file is gone: once the book, that document and the book again are
/// saved, the book exports. The update says so, and so does saving the document first.
#[test]
fn a_contents_update_without_the_book_file_is_complete_once_both_are_saved() -> TestResult {
    let root = tempfile::tempdir()?;
    for linked in [false, true] {
        for document_first in [false, true] {
            let case = format!("linked-{linked}-document-first-{document_first}");
            let docs = vec![("toc", toc_document(160.0, 140.0, true, "\t")), ("head", chapter("Head", 4, 1)?)];
            let mut f = BookFixture::new(root.path(), &case, docs)?;
            let file = f.dir.join("test.dcbook");
            let book = if linked { f.dir.join("link.dcbook") } else { file.clone() };
            if linked {
                if !link(&file, &book)? {
                    continue;
                }
                f.s.execute("book.open", &json!({"path": book, "discard": true}))?;
            }
            std::fs::remove_file(&file)?;
            let updated = f.s.execute("toc.update", &json!({}))?;
            assert!(updated["bookTocWarning"].as_str().is_some_and(|w| w.contains("then the book once more")), "{case}: {updated}");
            if document_first {
                let saved = f.s.execute("file.save", &json!({}))?;
                assert!(
                    saved["bookTocWarning"].as_str().is_some_and(|w| w.contains("Save the book, then this document again, then the book once more")),
                    "{case}: {saved}"
                );
            }
            f.s.execute("book.save", &json!({}))?;
            let saved = f.s.execute("file.save", &json!({}))?;
            assert!(saved.get("bookTocWarning").is_none(), "{case}: {saved}");
            // The document's save completed the book.
            f.s.execute("book.save", &json!({}))?;
            let mut again = open(&book)?;
            again.execute("book.exportPdf", &json!({"path": f.dir.join("book.pdf")})).map_err(|e| format!("{case}: {e}"))?;
        }
    }
    Ok(())
}

#[test]
fn update_numbering_of_an_empty_book_refuses_when_another_session_filled_it() -> TestResult {
    let root = tempfile::tempdir()?;
    let book = root.path().join("empty.dcbook");
    let file = root.path().join("a.designcraft");
    std::fs::write(&file, designcraft_format::save(&chapter("A", 1, 1)?)?)?;
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": book}))?;
    let mut other = open(&book)?;
    other.execute("book.add", &json!({"path": file}))?;
    other.execute("book.save", &json!({}))?;
    let e = s.execute("book.paginate", &json!({})).unwrap_err().to_string();
    assert!(e.contains(CHANGED_ON_DISK), "{e}");
    s.execute("book.save", &json!({"overwrite": true}))?;
    assert_eq!(s.execute("book.paginate", &json!({}))?["pages"], 0);
    Ok(())
}

/// The automation roots a book file lies in decide how it is compared, not whether a book that isn't written can be
/// updated: its chapters are what the command writes.
#[test]
fn numbering_and_synchronize_need_the_book_file_readable_or_writable_not_both() -> TestResult {
    let root = tempfile::tempdir()?;
    for folder in ["chapters", "read", "write", "neither"] {
        std::fs::create_dir(root.path().join(folder))?;
    }
    let at = |folder: &str| root.path().join(folder);
    let roots = AutomationRoots::new(&[&at("chapters"), &at("read")], &[&at("chapters"), &at("write")])?;
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Book {
        Unchanged,
        Changed,
        Deleted,
        /// Deleted with the folder it was in.
        FolderDeleted,
    }
    for command in ["book.paginate", "book.syncStyles"] {
        for (folder, comparable) in [("read", true), ("write", true), ("neither", false)] {
            for state in [Book::Unchanged, Book::Changed, Book::Deleted, Book::FolderDeleted] {
                let case = format!("{command}-{folder}-{state:?}");
                let chapters = ["a", "b"].map(|n| at("chapters").join(format!("{case}-{n}.designcraft")));
                std::fs::write(&chapters[0], designcraft_format::save(&toc_document(160.0, 140.0, true, "\t"))?)?;
                std::fs::write(&chapters[1], designcraft_format::save(&chapter("B", 1, 1)?)?)?;
                let book_folder = at(folder).join(&case);
                std::fs::create_dir(&book_folder)?;
                let book = book_folder.join("test.dcbook");
                std::fs::write(&book, serde_json::to_vec(&json!({"documents": chapters}))?)?;
                let mut s = open(&book)?;
                match state {
                    Book::Unchanged => {}
                    Book::Changed => std::fs::write(&book, serde_json::to_vec(&json!({"documents": [chapters[1], chapters[0]]}))?)?,
                    Book::Deleted => std::fs::remove_file(&book)?,
                    Book::FolderDeleted => std::fs::remove_dir_all(&book_folder)?,
                }
                let before = contents(&chapters)?;
                // The chapters are outside the book's folder.
                let result = confine(roots.as_ref(), || s.execute(command, &json!({"allowOutside": true})));
                if comparable && state != Book::Changed {
                    result.map_err(|e| format!("{case}: {e}"))?;
                    assert!(contents(&chapters)? != before, "{case}: nothing was written");
                } else {
                    let e = result.err().ok_or_else(|| format!("{case}: not refused"))?.to_string();
                    assert!(e.contains(NOT_UPDATED), "{case}: {e}");
                    assert_eq!(e.contains(CHANGED_ON_DISK), comparable, "{case}: {e}");
                    assert_eq!(e.contains("outside the read root"), !comparable, "{case}: {e}");
                    assert!(contents(&chapters)? == before, "{case}: a chapter was written");
                }
            }
        }
    }
    Ok(())
}

/// A sparse file, which Windows would write out in full.
#[cfg(unix)]
#[test]
fn an_update_refuses_a_book_file_too_large_to_compare() -> TestResult {
    let root = tempfile::tempdir()?;
    let mut f = BookFixture::new(root.path(), "large", vec![("toc", toc_document(160.0, 140.0, true, "\t")), ("head", chapter("Head", 1, 1)?)])?;
    f.s.execute("file.close", &json!({}))?;
    f.s.execute("book.move", &json!({"from": 0, "to": 1}))?;
    let chapters = ["toc", "head"].map(|n| f.dir.join(format!("{n}.designcraft")));
    let before = contents(&chapters)?;
    std::fs::OpenOptions::new().write(true).open(f.dir.join("test.dcbook"))?.set_len(crate::io::MAX_FILE_BYTES + 1)?;
    let e = f.s.execute("book.paginate", &json!({})).unwrap_err().to_string();
    assert!(e.contains(NOT_UPDATED) && !e.contains(CHANGED_ON_DISK), "{e}");
    assert!(contents(&chapters)? == before);
    Ok(())
}
