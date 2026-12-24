use super::{Book, ChapterBatch, MAX_BATCH_CHAPTERS, export_pdf_with, load, load_hashed, outside_book_folder, written_outside};
use crate::Session;
use serde_json::json;
use std::sync::Arc;

#[test]
fn a_commit_failure_reports_the_completed_prefix_and_cleans_staging() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.designcraft");
    let second = dir.path().join("second.designcraft");
    let third = dir.path().join("third.designcraft");
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let old = (*s.doc().unwrap().doc).clone();
    let mut changed = old.clone();
    changed.sections.first_mut().unwrap().start_number = Some(9);
    let old_bytes = designcraft_format::save(&old).unwrap();
    for path in [&first, &second, &third] {
        std::fs::write(path, &old_bytes).unwrap();
    }
    let mut batch = ChapterBatch::new(3, "book.paginate").unwrap();
    for path in [&first, &second, &third] {
        let (_, loaded) = load_hashed(path.to_str().unwrap()).unwrap();
        batch.stage(path.to_str().unwrap(), &changed, loaded).unwrap();
    }
    let staging = batch.directory.path().to_path_buf();
    let mut calls = 0;
    let error = batch
        .commit_with(|path, staged, _| {
            calls += 1;
            if path == second { Err(std::io::Error::other("synthetic disk full")) } else { crate::io::replace_with(path, staged) }
        })
        .unwrap_err()
        .to_string();
    assert_eq!(calls, 2);
    assert!(error.contains("synthetic disk full"), "{error}");
    assert!(error.contains(second.to_str().unwrap()), "{error}");
    let completed = error.split("completed chapter paths:").nth(1).unwrap();
    // The completed list uses debug formatting, which escapes Windows path separators.
    assert_eq!(completed.trim(), format!("{:?}", [first.to_str().unwrap()]), "{error}");
    assert_eq!(designcraft_format::load(&std::fs::read(first).unwrap()).unwrap().sections.first().unwrap().start_number, Some(9));
    assert_eq!(std::fs::read(second).unwrap(), old_bytes);
    assert_eq!(std::fs::read(third).unwrap(), old_bytes);
    assert!(!staging.exists(), "temporary chapter snapshots must be removed on a partial failure");
}

/// A chapter another session saves between the load and the commit keeps that session's bytes,
/// and the batch stops there, naming the chapters it already replaced.
#[test]
fn a_chapter_changed_after_loading_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.designcraft");
    let second = dir.path().join("second.designcraft");
    let third = dir.path().join("third.designcraft");
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let old = (*s.doc().unwrap().doc).clone();
    let mut changed = old.clone();
    changed.sections.first_mut().unwrap().start_number = Some(9);
    let old_bytes = designcraft_format::save(&old).unwrap();
    for path in [&first, &second, &third] {
        std::fs::write(path, &old_bytes).unwrap();
    }
    let mut batch = ChapterBatch::new(3, "book.paginate").unwrap();
    for path in [&first, &second, &third] {
        let (_, loaded) = load_hashed(path.to_str().unwrap()).unwrap();
        batch.stage(path.to_str().unwrap(), &changed, loaded).unwrap();
    }
    let other_session = b"saved by another session";
    let error = batch
        .commit_with(|path, staged, unchanged| {
            if path == second {
                std::fs::write(path, other_session)?;
            }
            crate::io::replace_checked(path, staged, unchanged)
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("changed on disk during the update"), "{error}");
    assert!(error.contains(second.to_str().unwrap()), "{error}");
    let completed = error.split("completed chapter paths:").nth(1).unwrap();
    assert_eq!(completed.trim(), format!("{:?}", [first.to_str().unwrap()]), "{error}");
    assert_ne!(std::fs::read(&first).unwrap(), old_bytes, "the chapter before it was replaced");
    assert_eq!(std::fs::read(&second).unwrap(), other_session);
    assert_eq!(std::fs::read(&third).unwrap(), old_bytes);
}

#[test]
fn chapter_record_limit_is_checked_before_staging_allocation() {
    let error = match ChapterBatch::new(MAX_BATCH_CHAPTERS + 1, "book.paginate") {
        Err(e) => e,
        Ok(_) => panic!("oversized book batch accepted"),
    };
    assert!(error.to_string().contains("4096"));
}

#[test]
fn pdf_export_never_holds_two_chapters_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for name in ["a.designcraft", "b.designcraft", "c.designcraft"] {
        let path = dir.path().join(name).to_string_lossy().into_owned();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
        s.execute("book.add", &json!({"path": path})).unwrap();
    }
    for p in [json!({}), json!({"pages": "2-3"})] {
        // Every chapter model read so far, seen through its styles without keeping them alive.
        let mut read = Vec::new();
        let (_, pages, _) = export_pdf_with(&s, &p, |path| {
            let held = read.iter().filter(|styles: &&std::sync::Weak<_>| styles.strong_count() > 0).count();
            assert_eq!(held, 0, "reading {path} while earlier chapters are still loaded ({p})");
            let d = load(path)?;
            read.push(Arc::downgrade(&d.styles));
            Ok(d)
        })
        .unwrap();
        assert!(pages > 1 && read.len() > pages, "chapters were not read through the loader: {pages} {}", read.len());
    }
}

/// A book over the chapter limit is refused for that, before its chapters are looked up on disk
/// or listed as outside the book's folder.
#[test]
fn an_oversized_book_is_refused_before_its_chapters_are_checked() {
    let here = std::env::current_dir().unwrap();
    let away = here.parent().expect("the working directory has a parent").join("dc-book-away").join("mine.designcraft");
    let mut s = Session::new();
    s.book = Some(Book {
        path: "Guide.dcbook".into(),
        documents: vec![away.to_string_lossy().into_owned(); MAX_BATCH_CHAPTERS + 1],
        style_source: 0,
        ..Default::default()
    });
    for command in ["book.paginate", "book.syncStyles", "book.outsideFolder"] {
        let error = s.execute(command, &json!({})).unwrap_err().to_string();
        assert!(error.contains("at most") && !error.contains("mine.designcraft"), "{command}: {error}");
    }
}

/// A book's folder is taken from the path it was stored with, which `book.new` does not resolve.
/// A relative book path left the folder relative while every chapter resolves absolute, so the
/// comparison mixed the two forms (noted in review of #1597).
#[test]
fn a_relative_book_path_still_knows_which_chapters_are_beside_it() {
    let here = std::env::current_dir().unwrap();
    let beside = here.join("sub").join("ch1.designcraft").to_string_lossy().into_owned();
    let elsewhere = here.join("other").join("mine.designcraft").to_string_lossy().into_owned();

    // `dir/Guide.dcbook`: the folder was the relative "sub", which no absolute chapter starts
    // with, so every chapter was reported as outside the book's own folder.
    let b = Book { path: "sub/Guide.dcbook".into(), documents: vec![beside.clone(), elsewhere.clone()], style_source: 0, ..Default::default() };
    assert_eq!(outside_book_folder(&b), vec![elsewhere.clone()], "only the chapter that really is elsewhere");

    // A bare name: the folder was empty, and every absolute path starts with an empty path, so
    // nothing was reported however far outside it lived. The chapter has to be outside the
    // working directory itself to test this -- `here/other/x` is inside `here`, and reporting it
    // would be wrong.
    //
    // A sibling of the working directory, not `temp_dir()`: that honours `TMPDIR`, and a `TMPDIR`
    // inside the working directory would leave the chapter inside the book's folder and fail the
    // test for a reason that has nothing to do with the code (noted in review).
    let outside = here.parent().expect("the working directory has a parent").join("dc-book-away");
    let away = outside.join("mine.designcraft").to_string_lossy().into_owned();
    let b = Book { path: "Guide.dcbook".into(), documents: vec![beside.clone(), away.clone()], style_source: 0, ..Default::default() };
    assert_eq!(outside_book_folder(&b), vec![away.clone()], "the chapter outside the working directory is reported");

    // `..` in the book's path: `std::path::absolute` keeps it while the chapters' resolution
    // folds it, so the folder was `here/sub/..` -- which `here/sub/ch1.designcraft` does not
    // start with, and every chapter was reported as outside (noted in review).
    let b =
        Book { path: "sub/../sub/Guide.dcbook".into(), documents: vec![beside.clone(), elsewhere.clone()], style_source: 0, ..Default::default() };
    assert_eq!(outside_book_folder(&b), vec![elsewhere.clone()], "the folder is folded as the chapters are");

    // And one that climbs out of the working directory: the chapter beside the book is now the
    // one outside, so the comparison is following the book rather than the working directory.
    let b = Book { path: "../dc-book-away/Guide.dcbook".into(), documents: vec![beside.clone(), away], style_source: 0, ..Default::default() };
    assert_eq!(outside_book_folder(&b), vec![beside], "the book's own folder is what counts");
}

/// A chapter is judged by where a write to it lands, not by its name: a folder inside the book's
/// that is a link out, or a chapter file that is one, is reported, and a link that stays inside
/// the book's folder is not (noted in review).
#[cfg(unix)]
#[test]
fn a_chapter_reached_through_a_link_is_judged_by_where_the_link_goes() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let (book, outside) = (root.path().join("book"), root.path().join("outside"));
    std::fs::create_dir_all(book.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    for f in [book.join("ch1.designcraft"), book.join("sub").join("ch2.designcraft"), outside.join("mine.designcraft")] {
        std::fs::write(f, b"").unwrap();
    }
    symlink(&outside, book.join("linked")).unwrap(); // a folder that leads out
    symlink(outside.join("mine.designcraft"), book.join("alias.designcraft")).unwrap(); // a file that does
    symlink(book.join("sub"), book.join("inner")).unwrap(); // a folder that stays in

    let named = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    let (linked, alias) = (named(book.join("linked").join("mine.designcraft")), named(book.join("alias.designcraft")));
    let b = Book {
        path: named(book.join("Guide.dcbook")),
        documents: vec![
            named(book.join("ch1.designcraft")),
            linked.clone(),
            alias.clone(),
            named(book.join("inner").join("ch2.designcraft")),
            named(book.join("sub").join("not-yet.designcraft")),
        ],
        style_source: 0,
        ..Default::default()
    };
    assert_eq!(outside_book_folder(&b), vec![linked, alias.clone()], "the two links out, and nothing that stays inside");
    // What is listed to ask about is the file that would be written: the link's target, not the
    // name in the book's folder.
    let target = std::fs::canonicalize(outside.join("mine.designcraft")).unwrap().to_string_lossy().into_owned();
    assert_eq!(written_outside(&b, "book.paginate").iter().filter(|w| **w == target).count(), 2, "both links name the file they write");
    assert!(!written_outside(&b, "book.paginate").contains(&alias), "not the name of the link");
}

/// The style source is skipped by its place in the book, not by its name: a second entry with the
/// same path is still written, so it is still asked about.
#[test]
fn a_second_entry_with_the_source_path_is_still_written_and_listed() {
    let here = std::env::current_dir().unwrap();
    let away = here.parent().expect("the working directory has a parent").join("dc-book-away").join("mine.designcraft");
    let away = away.to_string_lossy().into_owned();
    let b = Book { path: "Guide.dcbook".into(), documents: vec![away.clone(), away.clone()], style_source: 0, ..Default::default() };
    assert_eq!(written_outside(&b, "book.syncStyles").len(), 1, "only the entry that is not the source");
    assert_eq!(written_outside(&b, "book.paginate").len(), 2);
}

/// Merging chapters drops their page transitions, and the warning says so for a chapter only when
/// an exported page carries one: a transition on a spread left out of the export is not lost
/// (noted in review).
#[test]
fn a_transition_warning_names_only_chapters_whose_exported_pages_had_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for name in ["a.designcraft", "b.designcraft"] {
        let path = dir.path().join(name).to_string_lossy().into_owned();
        s.execute("file.new", &json!({"width": 200, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        if name == "a.designcraft" {
            // Only A's second page has one.
            s.execute("page.transition", &json!({"pages": [2], "kind": "fade"})).unwrap();
        }
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
        s.execute("book.add", &json!({"path": path})).unwrap();
    }
    let lost = |pages: Option<&str>| -> Vec<String> {
        let p = pages.map_or(json!({}), |pages| json!({"pages": pages}));
        let (_, _, warnings) = export_pdf_with(&s, &p, load).unwrap();
        warnings.into_iter().filter(|w| w.contains("transitions are lost")).collect()
    };
    // A1 and B1: A's transition sits on A2, which is not exported.
    assert_eq!(lost(Some("1,3")), Vec::<String>::new());
    // A2 and B1: it is.
    let w = lost(Some("2,3"));
    assert!(w.len() == 1 && w[0].contains("a.designcraft"), "{w:?}");
    // The whole book: the same.
    let w = lost(None);
    assert!(w.len() == 1 && w[0].contains("a.designcraft"), "{w:?}");
}

/// The source's paragraph and character styles bring the stand-ins of their rules, and a
/// chapter's own for a replaced style go.
#[test]
fn synchronized_styles_carry_the_stand_ins_of_their_rules() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold (Body)"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
    let mut source = (*s.doc().unwrap().doc).clone();
    let mut chapter = source.clone();
    let names = |from: &str, to: &str| designcraft_doc::RuleNames { chars: [(from.to_string(), to.to_string())].into(), ..Default::default() };
    let st = Arc::make_mut(&mut source.styles);
    st.rule_names.insert("Body".into(), names("Bold", "Bold (Body)"));
    st.stand_ins.insert("Bold (Body)".into());
    let st = Arc::make_mut(&mut chapter.styles);
    st.rule_names.insert("Head".into(), names("Bold", "Bold (Body)"));
    st.stand_ins.insert("Bold".into());
    let paths = [dir.path().join("source.designcraft"), dir.path().join("chapter.designcraft")];
    std::fs::write(&paths[0], designcraft_format::save(&source).unwrap()).unwrap();
    std::fs::write(&paths[1], designcraft_format::save(&chapter).unwrap()).unwrap();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for path in &paths {
        s.execute("book.add", &json!({"path": path.to_string_lossy()})).unwrap();
    }
    s.execute("book.syncStyles", &json!({})).unwrap();
    let synced = designcraft_format::load(&std::fs::read(&paths[1]).unwrap()).unwrap();
    assert_eq!(synced.styles.rule_names, source.styles.rule_names);
    assert_eq!(synced.styles.stand_ins, source.styles.stand_ins);
}

/// A chapter's own style keeps no rule on a stand-in the sync replaced with an ordinary style.
#[test]
fn synchronizing_drops_a_chapters_mapping_to_a_replaced_stand_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold (Body)"})).unwrap();
    let source = (*s.doc().unwrap().doc).clone();
    s.execute("style.paragraph.create", &json!({"name": "Own"})).unwrap();
    let mut chapter = (*s.doc().unwrap().doc).clone();
    let st = Arc::make_mut(&mut chapter.styles);
    let chars = [("Bold".to_string(), "Bold (Body)".to_string())].into();
    st.rule_names.insert("Own".into(), designcraft_doc::RuleNames { chars, ..Default::default() });
    st.stand_ins.insert("Bold (Body)".into());
    let paths = [dir.path().join("source.designcraft"), dir.path().join("chapter.designcraft")];
    std::fs::write(&paths[0], designcraft_format::save(&source).unwrap()).unwrap();
    std::fs::write(&paths[1], designcraft_format::save(&chapter).unwrap()).unwrap();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for path in &paths {
        s.execute("book.add", &json!({"path": path.to_string_lossy()})).unwrap();
    }
    s.execute("book.syncStyles", &json!({})).unwrap();
    let synced = designcraft_format::load(&std::fs::read(&paths[1]).unwrap()).unwrap();
    assert!(synced.styles.para("Own").is_some());
    assert!(synced.styles.rule_names.is_empty(), "{:?}", synced.styles.rule_names);
}

/// With character styles off, the chapter doesn't get the source's stand-in, so the source's
/// mapping can't apply the chapter's ordinary style of that name.
#[test]
fn synchronizing_paragraph_styles_only_maps_no_rule_to_a_chapters_namesake() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold (Body)"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    let chapter = (*s.doc().unwrap().doc).clone();
    let mut source = chapter.clone();
    let st = Arc::make_mut(&mut source.styles);
    let chars = [("Bold".to_string(), "Bold (Body)".to_string())].into();
    st.rule_names.insert("Body".into(), designcraft_doc::RuleNames { chars, ..Default::default() });
    st.stand_ins.insert("Bold (Body)".into());
    let paths = [dir.path().join("source.designcraft"), dir.path().join("chapter.designcraft")];
    std::fs::write(&paths[0], designcraft_format::save(&source).unwrap()).unwrap();
    std::fs::write(&paths[1], designcraft_format::save(&chapter).unwrap()).unwrap();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for path in &paths {
        s.execute("book.add", &json!({"path": path.to_string_lossy()})).unwrap();
    }
    s.execute("book.syncOptions", &json!({"characterStyles": false})).unwrap();
    s.execute("book.syncStyles", &json!({})).unwrap();
    let synced = designcraft_format::load(&std::fs::read(&paths[1]).unwrap()).unwrap();
    assert!(synced.styles.rule_names.is_empty(), "{:?}", synced.styles.rule_names);
}

/// The source's mapping to an ordinary style stays where the chapter held that name as a stand-in.
#[test]
fn synchronizing_keeps_the_sources_mapping_to_a_chapters_former_stand_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bold"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Other"})).unwrap();
    let mut chapter = (*s.doc().unwrap().doc).clone();
    Arc::make_mut(&mut chapter.styles).stand_ins.insert("Other".into());
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    let mut source = (*s.doc().unwrap().doc).clone();
    let chars = [("Bold".to_string(), "Other".to_string())].into();
    Arc::make_mut(&mut source.styles).rule_names.insert("Body".into(), designcraft_doc::RuleNames { chars, ..Default::default() });
    let paths = [dir.path().join("source.designcraft"), dir.path().join("chapter.designcraft")];
    std::fs::write(&paths[0], designcraft_format::save(&source).unwrap()).unwrap();
    std::fs::write(&paths[1], designcraft_format::save(&chapter).unwrap()).unwrap();
    s.execute("book.new", &json!({"path": dir.path().join("book.dcbook").to_string_lossy()})).unwrap();
    for path in &paths {
        s.execute("book.add", &json!({"path": path.to_string_lossy()})).unwrap();
    }
    s.execute("book.syncStyles", &json!({})).unwrap();
    let synced = designcraft_format::load(&std::fs::read(&paths[1]).unwrap()).unwrap();
    assert!(!synced.styles.stand_ins.contains("Other"));
    assert_eq!(synced.styles.rule_names.get("Body"), source.styles.rule_names.get("Body"));
}
