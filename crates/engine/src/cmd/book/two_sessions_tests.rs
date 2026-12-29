//! Two sessions with the same book open: a command that writes the book's chapters goes by the book file this session
//! knows, and refuses once another session has saved it.

use super::{BOOK_MISSING, CHANGED_ON_DISK, NOT_UPDATED};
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
    /// Deleted with the folder it was in.
    FolderDeleted,
    /// Its folder deleted, and a file made in the folder's place.
    FileForFolder,
    /// Opened through a link, and the file it leads to deleted.
    LinkTargetDeleted,
    /// Opened through a link, and the folder it leads into deleted.
    LinkFolderDeleted,
    /// Changed, then replaced by this session's Save Book.
    Replaced,
    /// Something this session can't compare: a folder in the file's place.
    Unreadable,
    /// The same: a link to itself in the file's place.
    LinkLoop,
}

impl BookFile {
    const ALL: [Self; 10] = [
        Self::Unchanged,
        Self::Changed,
        Self::Deleted,
        Self::FolderDeleted,
        Self::FileForFolder,
        Self::LinkTargetDeleted,
        Self::LinkFolderDeleted,
        Self::Replaced,
        Self::Unreadable,
        Self::LinkLoop,
    ];

    fn missing(self) -> bool {
        matches!(self, Self::Deleted | Self::FolderDeleted | Self::FileForFolder | Self::LinkTargetDeleted | Self::LinkFolderDeleted)
    }

    /// Whether automation roots refuse the book's path, wherever they lie. Windows reports a file in a folder's place as
    /// nothing being there, which they allow.
    fn refused_by_roots(self) -> bool {
        matches!(self, Self::LinkTargetDeleted | Self::LinkFolderDeleted) || (self == Self::FileForFolder && cfg!(unix))
    }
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

/// Opens the fixture's book anew where `state` needs it: in a folder of its own, or through a link. Returns the book's
/// path as opened, and the file behind it.
fn reopen_for(f: &mut BookFixture, state: BookFile) -> TestResult<Option<(PathBuf, PathBuf)>> {
    let plain = f.dir.join("test.dcbook");
    let in_folder = matches!(state, BookFile::FolderDeleted | BookFile::FileForFolder);
    if !in_folder && !matches!(state, BookFile::LinkTargetDeleted | BookFile::LinkFolderDeleted) {
        return Ok(Some((plain.clone(), plain)));
    }
    let folder = f.dir.join("books");
    let file = folder.join("test.dcbook");
    std::fs::create_dir(&folder)?;
    let chapters = ["toc", "head", "tail"].map(|n| f.dir.join(format!("{n}.designcraft")));
    std::fs::write(&file, serde_json::to_vec_pretty(&json!({"documents": chapters}))?)?;
    let opened = if in_folder { file.clone() } else { f.dir.join("link.dcbook") };
    if opened != file && !link(&file, &opened)? {
        return Ok(None);
    }
    f.s.execute("book.open", &json!({"path": opened, "discard": true}))?;
    Ok(Some((opened, file)))
}

/// Brings the book file into `state`, with the book open in `s`; false where a test can't. `book` is its path as opened,
/// `file` the file behind it.
fn bring_about(state: BookFile, s: &mut Session, book: &Path, file: &Path) -> TestResult<bool> {
    use BookFile::{Changed, Deleted, FileForFolder, FolderDeleted, LinkFolderDeleted, LinkLoop, LinkTargetDeleted, Replaced, Unchanged, Unreadable};
    match state {
        Unchanged => {}
        Changed | Replaced => {
            let mut other = open(book)?;
            other.execute("book.move", &json!({"from": 2, "to": 0}))?;
            other.execute("book.save", &json!({}))?;
            if state == Replaced {
                s.execute("book.save", &json!({"overwrite": true}))?;
            }
        }
        Deleted | LinkTargetDeleted => std::fs::remove_file(file)?,
        FolderDeleted | LinkFolderDeleted | FileForFolder => {
            let folder = file.parent().ok_or("folder")?;
            std::fs::remove_dir_all(folder)?;
            if state == FileForFolder {
                std::fs::write(folder, "a file")?;
            }
        }
        Unreadable => {
            std::fs::remove_file(book)?;
            std::fs::create_dir(book)?;
        }
        LinkLoop => {
            std::fs::remove_file(book)?;
            return link(book, book);
        }
    }
    Ok(true)
}

/// Every command that writes the chapters refuses, with nothing changed, when the book file is another version or can't
/// be compared. A missing one stops only the commands that record a table of contents in the book. What the refusal
/// advises works. Inside automation roots a path they refuse can't be compared either.
#[test]
fn the_updating_commands_go_by_the_book_file_this_session_knows() -> TestResult {
    use BookFile::{Changed, Deleted, LinkLoop, LinkTargetDeleted, Unreadable};
    let root = tempfile::tempdir()?;
    // The last two update the open contents document and write the other chapters.
    let commands = [("book.paginate", false), ("book.syncStyles", false), ("book.refreshToc", false), ("toc.update", true), ("toc.generate", true)];
    for (command, contents_open) in commands {
        // One command of each kind also inside roots: where looking the file up differs, and for the advice to overwrite.
        let with_roots = matches!(command, "book.paginate" | "book.refreshToc");
        let confined = BookFile::ALL.into_iter().filter(|s| with_roots && (s.missing() || matches!(s, Changed | LinkLoop))).map(|s| (s, true));
        for (state, confined) in BookFile::ALL.into_iter().map(|s| (s, false)).chain(confined) {
            let case = format!("{command}-{state:?}-{confined}");
            let docs = vec![("toc", toc_document(160.0, 140.0, true, "\t")), ("head", chapter("Head", 4, 1)?), ("tail", chapter("Tail", 3, 1)?)];
            let mut f = BookFixture::new(root.path(), &case, docs)?;
            if !contents_open {
                f.s.execute("file.close", &json!({}))?;
            }
            let Some((book, file)) = reopen_for(&mut f, state)? else { continue };
            let chapters = ["toc", "head", "tail"].map(|n| f.dir.join(format!("{n}.designcraft")));
            let roots = if confined { AutomationRoots::new(&[&f.dir], &[&f.dir])? } else { None };
            let run = |s: &mut Session, id: &str, params: &Value| confine(roots.as_ref(), || s.execute(id, params));
            // This session: head, tail, toc, not saved. The other one: tail, toc, head.
            f.s.execute("book.move", &json!({"from": 0, "to": 2}))?;
            if !bring_about(state, &mut f.s, &book, &file)? {
                continue;
            }
            let (before, book_before, session_before) = (contents(&chapters)?, std::fs::read(&book).ok(), session_book(&f.s)?);
            let open_before: Option<Arc<Document>> = f.s.active().map(|st| st.doc.clone());
            // In a folder of its own the book has every chapter outside it.
            let mut params = json!({"allowOutside": true});
            if command == "toc.generate" {
                params["scope"] = json!("entireBook");
                params["styles"] = json!(["Head"]);
            }

            let mut result = run(&mut f.s, command, &params);

            assert_eq!(std::fs::read(&book).ok(), book_before, "{case}: only Save Book writes the book file");
            let records_contents = matches!(command, "book.refreshToc" | "toc.update" | "toc.generate");
            let missing = state.missing() && !(confined && state.refused_by_roots());
            let comparable = !matches!(state, Unreadable | LinkLoop) && missing == state.missing();
            if state == Changed || !comparable || (missing && records_contents) {
                let e = result.err().ok_or_else(|| format!("{case}: not refused"))?.to_string();
                assert!(e.contains(NOT_UPDATED), "{case}: {e}");
                assert_eq!(e.contains(CHANGED_ON_DISK), state == Changed, "{case}: {e}");
                assert_eq!(e.contains(BOOK_MISSING), missing, "{case}: {e}");
                assert!(contents(&chapters)? == before, "{case}: a chapter was written");
                assert_eq!(session_book(&f.s)?, session_before, "{case}: the session's book changed");
                let same = match (&open_before, f.s.active()) {
                    (Some(old), Some(st)) => Arc::ptr_eq(old, &st.doc),
                    (old, now) => old.is_none() && now.is_none(),
                };
                assert!(same, "{case}: the open document changed");
                if state == Changed {
                    run(&mut f.s, "book.save", &json!({"overwrite": true}))?;
                } else if state == Deleted || (state == LinkTargetDeleted && !confined) {
                    run(&mut f.s, "book.save", &json!({}))?;
                } else {
                    assert!(e.contains("book.saveAs"), "{case}: {e}");
                    assert!(run(&mut f.s, "book.save", &json!({})).is_err(), "{case}: only another file helps");
                    run(&mut f.s, "book.saveAs", &json!({"path": f.dir.join("again.dcbook")})).map_err(|e| format!("{case}: {e}"))?;
                }
                result = run(&mut f.s, command, &params);
            }
            result.map_err(|e| format!("{case}: {e}"))?;
            assert!(std::fs::read(&chapters[1])? != before[1], "{case}: nothing was written");
            if command != "book.syncStyles" {
                assert!(first_page(&chapters[1])? < first_page(&chapters[2])?, "{case}: numbered in this session's order");
                assert_eq!(first_page(&chapters[1])?, 1, "{case}: numbered in this session's order");
            }
            if command == "book.refreshToc" {
                assert_eq!(f.s.execute("book.tocFreshness", &json!({}))?["fresh"], true, "{case}: the table is recorded");
            }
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

/// Runs `command` on a book in `folder` of `root` with its file in `state`, and checks what the roots allow. The book's
/// chapters lie in a folder that may be read and written.
fn check_scope(root: &Path, command: &str, folder: &str, state: BookFile) -> TestResult {
    let at = |folder: &str| root.join(folder);
    let roots = AutomationRoots::new(&[&at("chapters"), &at("read")], &[&at("chapters"), &at("write")])?;
    let case = format!("{command}-{folder}-{state:?}");
    let chapters = ["a", "b", "c"].map(|n| at("chapters").join(format!("{case}-{n}.designcraft")));
    std::fs::write(&chapters[0], designcraft_format::save(&toc_document(160.0, 140.0, true, "\t"))?)?;
    for path in &chapters[1..] {
        std::fs::write(path, designcraft_format::save(&chapter("B", 1, 1)?)?)?;
    }
    let book_folder = at(folder).join(&case);
    std::fs::create_dir(&book_folder)?;
    let file = book_folder.join("test.dcbook");
    std::fs::write(&file, serde_json::to_vec(&json!({"documents": chapters}))?)?;
    let book = if state == BookFile::LinkTargetDeleted { book_folder.join("link.dcbook") } else { file.clone() };
    if book != file && !link(&file, &book)? {
        return Ok(());
    }
    let mut s = open(&book)?;
    bring_about(state, &mut s, &book, &file)?;
    let before = contents(&chapters)?;
    let mut run = |id: &str, params: &Value| confine(roots.as_ref(), || s.execute(id, params));
    // The chapters are outside the book's folder.
    let params = json!({"allowOutside": true});

    let result = run(command, &params);

    // The book records the table of contents, so that command needs to read the file.
    let records_contents = command == "book.refreshToc";
    let comparable = !state.refused_by_roots() && (folder == "read" || (folder == "write" && !records_contents));
    if comparable && state != BookFile::Changed && !(records_contents && state.missing()) {
        result.map_err(|e| format!("{case}: {e}"))?;
        assert!(contents(&chapters)? != before, "{case}: nothing was written");
        return Ok(());
    }
    let e = result.err().ok_or_else(|| format!("{case}: not refused"))?.to_string();
    assert!(e.contains(NOT_UPDATED), "{case}: {e}");
    assert_eq!(e.contains(CHANGED_ON_DISK), comparable && state == BookFile::Changed, "{case}: {e}");
    assert_eq!(e.contains(BOOK_MISSING), comparable && state.missing(), "{case}: {e}");
    assert_eq!(e.contains(super::CANNOT_CHECK.0), !comparable, "{case}: {e}");
    assert!(contents(&chapters)? == before, "{case}: a chapter was written");
    if !comparable {
        run("book.saveAs", &json!({"path": at("chapters").join(format!("{case}.dcbook"))})).map_err(|e| format!("{case}: {e}"))?;
        run(command, &params).map_err(|e| format!("{case}: the advice doesn't help: {e}"))?;
        assert!(contents(&chapters)? != before, "{case}: nothing was written");
    }
    Ok(())
}

/// The automation roots a book file lies in decide how it is compared. Update Numbering needs it readable or writable,
/// not both, since its chapters are what it writes; Refresh Table of Contents needs it readable.
#[test]
fn the_roots_around_the_book_file_decide_how_an_update_compares_it() -> TestResult {
    use BookFile::{Changed, Deleted, FileForFolder, FolderDeleted, LinkTargetDeleted, Unchanged};
    let root = tempfile::tempdir()?;
    for folder in ["chapters", "read", "write", "neither"] {
        std::fs::create_dir(root.path().join(folder))?;
    }
    for command in ["book.paginate", "book.refreshToc"] {
        for folder in ["read", "write", "neither"] {
            for state in [Unchanged, Changed, Deleted, FolderDeleted, FileForFolder, LinkTargetDeleted] {
                check_scope(root.path(), command, folder, state)?;
            }
        }
    }
    Ok(())
}

/// Advice to save the book would not help while a chapter can't be written, and following it would replace the other
/// session's book for nothing.
#[test]
fn a_chapter_that_cannot_be_written_is_refused_before_the_book_file() -> TestResult {
    let root = tempfile::tempdir()?;
    for (command, contents_open) in [("book.paginate", false), ("book.refreshToc", false), ("toc.update", true)] {
        for state in [BookFile::Changed, BookFile::Deleted] {
            let case = format!("{command}-{state:?}");
            let docs = vec![("toc", toc_document(160.0, 140.0, true, "\t")), ("head", chapter("Head", 4, 1)?), ("tail", chapter("Tail", 3, 1)?)];
            let mut f = BookFixture::new(root.path(), &case, docs)?;
            if !contents_open {
                f.s.execute("file.close", &json!({}))?;
            }
            f.s.execute("book.move", &json!({"from": 0, "to": 2}))?;
            let book = f.dir.join("test.dcbook");
            bring_about(state, &mut f.s, &book, &book)?;
            let elsewhere = root.path().join(format!("{case}-elsewhere"));
            std::fs::create_dir(&elsewhere)?;
            let roots = AutomationRoots::new(&[&f.dir], &[&elsewhere])?;
            let e = confine(roots.as_ref(), || f.s.execute(command, &json!({}))).unwrap_err().to_string();
            assert!(e.contains("outside the write root"), "{case}: {e}");
            assert!(!e.contains(CHANGED_ON_DISK) && !e.contains(BOOK_MISSING), "{case}: {e}");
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

/// A caller who may write the book file but not read it learns nothing from `replaces`: a right and a wrong guess get the
/// same answer, and the file is kept. Saving without `replaces` works there.
#[test]
fn replaces_needs_a_book_file_the_caller_may_read() -> TestResult {
    let root = tempfile::tempdir()?;
    let at = |folder: &str| root.path().join(folder);
    for folder in ["read", "write"] {
        std::fs::create_dir(at(folder))?;
    }
    let roots = AutomationRoots::new(&[&at("read")], &[&at("write")])?;
    let book = at("write").join("test.dcbook");
    let theirs = serde_json::to_vec(&json!({"documents": ["theirs.designcraft"]}))?;
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": book}))?;
    let mine = std::fs::read(&book)?;
    // The version this session knows is refused in the same words.
    for on_disk in [&theirs, &mine] {
        std::fs::write(&book, on_disk)?;
        let right = super::manifest_digest(s.book.as_ref().ok_or("no book")?)?.ok_or("no file")?;
        let answers = [right, "0".repeat(64)].map(|guess| {
            confine(roots.as_ref(), || s.execute("book.save", &json!({"overwrite": true, "replaces": guess}))).map_err(|e| e.to_string())
        });
        assert!(answers[0].as_ref().is_err_and(|e| e.contains("read access")), "{answers:?}");
        assert_eq!(answers[0], answers[1]);
        assert!(std::fs::read(&book)? == *on_disk, "nothing is replaced");
    }
    std::fs::write(&book, &theirs)?;
    let e = confine(roots.as_ref(), || s.execute("book.save", &json!({}))).unwrap_err().to_string();
    assert!(e.contains(CHANGED_ON_DISK), "{e}");
    confine(roots.as_ref(), || s.execute("book.save", &json!({"overwrite": true})))?;
    assert!(std::fs::read(&book)? != theirs);
    Ok(())
}
