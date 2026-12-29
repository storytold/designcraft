//! Running Update Numbering again on a book that is already numbered changes nothing: the
//! chapter files are not rewritten and their spreads keep their ids (#4010 review).

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use designcraft_doc::PageSide;
use serde_json::json;

use super::{load, start_at};
use crate::Session;

/// One facing-pages chapter per entry of `pages`, each with a text frame on its first spread,
/// added to a new book. Returns the book's session and the chapter paths.
fn book_of(dir: &Path, pages: &[u32]) -> (Session, Vec<PathBuf>) {
    let mut s = Session::new();
    let paths: Vec<PathBuf> = (0..pages.len()).map(|i| dir.join(format!("ch{i}.designcraft"))).collect();
    for (path, n) in paths.iter().zip(pages) {
        s.execute("file.new", &json!({"pages": n, "facingPages": true})).unwrap();
        s.execute("frame.create", &json!({"rect": [72.3, 72.7, 400.1, 300.9], "content": "text", "text": "Chapter text"})).unwrap();
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
    }
    s.execute("book.new", &json!({"path": dir.join("book.dcbook").to_string_lossy()})).unwrap();
    for path in &paths {
        s.execute("book.add", &json!({"path": path.to_string_lossy()})).unwrap();
    }
    (s, paths)
}

/// The bytes of every chapter, and the ids of its spreads.
fn state(paths: &[PathBuf]) -> Vec<(Vec<u8>, Vec<u64>)> {
    paths
        .iter()
        .map(|p| {
            let d = load(&p.to_string_lossy()).unwrap();
            (std::fs::read(p).unwrap(), d.spreads.iter().map(|sp| sp.id.0).collect())
        })
        .collect()
}

/// Put every chapter's modification time far in the past, so a rewrite shows.
fn age(paths: &[PathBuf]) -> SystemTime {
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for p in paths {
        std::fs::File::options().write(true).open(p).unwrap().set_modified(old).unwrap();
    }
    old
}

fn sides(path: &Path) -> Vec<PageSide> {
    load(&path.to_string_lossy()).unwrap().spreads.iter().flat_map(|sp| sp.pages.iter().map(|p| p.side)).collect()
}

#[test]
fn a_second_update_rewrites_no_chapter_and_keeps_spread_ids() {
    let dir = tempfile::tempdir().unwrap();
    let chapter_pages = [3, 2, 4];
    let (mut s, paths) = book_of(dir.path(), &chapter_pages);
    s.execute("book.paginate", &json!({})).unwrap();
    let first = state(&paths);
    let old = age(&paths);
    let answer = s.execute("book.paginate", &json!({})).unwrap();
    assert_eq!(answer["pages"], chapter_pages.iter().sum::<u32>());
    assert!(state(&paths) == first, "bytes or spread ids changed by the second update");
    for p in &paths {
        assert_eq!(std::fs::metadata(p).unwrap().modified().unwrap(), old, "{} was rewritten", p.display());
    }
}

/// A chapter saved by an older build has the right start number but its pages laid out for
/// another one. The number alone says nothing: the first update fixes the sides, the second
/// leaves the result alone.
#[test]
fn a_chapter_with_the_right_number_on_the_wrong_side_is_fixed_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, paths) = book_of(dir.path(), &[1, 3]);
    // The first chapter is numbered already; the second starts at 2 (right) but is still laid
    // out as if it started at 1.
    let mut first = load(&paths[0].to_string_lossy()).unwrap();
    start_at(&mut first, 1);
    std::fs::write(&paths[0], designcraft_format::save(&first).unwrap()).unwrap();
    let mut second = load(&paths[1].to_string_lossy()).unwrap();
    start_at(&mut second, 2);
    std::fs::write(&paths[1], designcraft_format::save(&second).unwrap()).unwrap();
    assert_eq!(sides(&paths[1]), [PageSide::Right, PageSide::Left, PageSide::Right], "laid out for number 1");

    s.execute("book.paginate", &json!({})).unwrap();
    assert_eq!(sides(&paths[1]), [PageSide::Left, PageSide::Right, PageSide::Left], "pages 2, 3 and 4");
    let fixed = state(&paths);
    let old = age(&paths);
    s.execute("book.paginate", &json!({})).unwrap();
    assert!(state(&paths) == fixed, "bytes or spread ids changed by the second update");
    for p in &paths {
        assert_eq!(std::fs::metadata(p).unwrap().modified().unwrap(), old, "{} was rewritten", p.display());
    }
}

/// A page alone in a spread that doesn't shuffle stays there. One without a side, from a spread made
/// without facing pages, takes its side from its number.
#[test]
fn updating_numbering_gives_a_standalone_page_without_a_side_one_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, paths) = book_of(dir.path(), &[5]);
    let path = paths[0].to_string_lossy();
    let mut chapter = load(&path).unwrap();
    let spread = std::sync::Arc::make_mut(&mut chapter.spreads[0]);
    spread.allow_shuffle = false;
    spread.pages[0].side = PageSide::Single;
    let page = spread.pages[0].id;
    std::fs::write(&paths[0], designcraft_format::save(&chapter).unwrap()).unwrap();

    s.execute("book.paginate", &json!({})).unwrap();

    let chapter = load(&path).unwrap();
    let spread = &chapter.spreads[0];
    assert!(!spread.allow_shuffle);
    assert_eq!(spread.pages.len(), 1);
    assert_eq!(spread.pages[0].id, page);
    assert_eq!(spread.pages[0].side, PageSide::Right);
    let fixed = state(&paths);
    let old = age(&paths);
    s.execute("book.paginate", &json!({})).unwrap();
    assert!(state(&paths) == fixed);
    assert_eq!(std::fs::metadata(&paths[0]).unwrap().modified().unwrap(), old);
}

#[test]
fn outside_folder_warns_before_a_layout_only_write() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, paths) = book_of(dir.path(), &[1]);
    let path = paths[0].to_string_lossy();
    s.execute("book.paginate", &json!({})).unwrap();
    let mut chapter = load(&path).unwrap();
    let side = chapter.spreads[0].pages[0].side;
    std::sync::Arc::make_mut(&mut chapter.spreads[0]).pages[0].side = PageSide::Left;
    std::fs::write(&paths[0], designcraft_format::save(&chapter).unwrap()).unwrap();

    // The next book replaces this one, which has a chapter it hasn't saved.
    s.execute("book.save", &json!({})).unwrap();
    let inside = dir.path().join("inside");
    std::fs::create_dir(&inside).unwrap();
    s.execute("book.new", &json!({"path": inside.join("book.dcbook").to_string_lossy()})).unwrap();
    s.execute("book.add", &json!({"path": path})).unwrap();
    let asked = s.execute("book.outsideFolder", &json!({})).unwrap();
    assert_eq!(asked["chapters"], json!([super::real_location(&paths[0])]));
    let before = state(&paths);
    assert!(s.execute("book.paginate", &json!({})).is_err());
    assert!(state(&paths) == before);

    s.execute("book.paginate", &json!({"allowOutside": true})).unwrap();
    let repaired = load(&path).unwrap();
    assert_eq!(repaired.sections, chapter.sections);
    assert_eq!(repaired.settings.chapter_number, chapter.settings.chapter_number);
    assert_eq!(repaired.spreads[0].pages[0].side, side);
}
