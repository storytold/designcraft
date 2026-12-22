//! Document fonts: the fonts in a `Document Fonts` folder beside a document, loaded for that
//! document alone (its scope) ahead of the installed fonts of the same name; damaged, oversized
//! and surplus files are skipped.

use std::path::{Path, PathBuf};

use crate::fontdb::{Arc, DOCUMENT_FONTS_FOLDER, FALLBACK_FAMILY, FontDb, FontSource, MAX_DOCUMENT_FONT_BYTES, MAX_DOCUMENT_FONT_FILES};
use crate::testing::{font_with, font_with_names, font_with_wws, with_fs_type, with_names, with_table_u16};

/// An empty temporary folder unique to `name` and this process.
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dc-docfonts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_font(dir: &Path, file: &str, family: &str, chars: &[char]) -> PathBuf {
    let path = dir.join(file);
    std::fs::write(&path, font_with(family, chars).unwrap()).unwrap();
    path
}

#[test]
fn document_fonts_load_ahead_of_installed_ones() {
    let root = temp_dir("precedence");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    write_font(&system, "installed.ttf", "DocFont Precedence", &['a']);
    let file = write_font(&folder, "doc.ttf", "DocFont Precedence", &['b']);

    let db = FontDb::with_font_dirs(vec![system]);
    // The installed face is loaded first (the document was composed before its folder appeared).
    let installed = db.face("DocFont Precedence", "Regular");
    assert!(installed.covers('a') && matches!(installed.source, FontSource::Installed(_)), "{:?}", installed.source);

    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.skipped.len()), (1, 0), "{:?}", r.skipped);
    let face = db.scoped(r.scope).face("DocFont Precedence", "Regular");
    assert!(face.covers('b'), "the document's face wins");
    assert_eq!(face.source, FontSource::Document(file.clone()));
    assert_eq!(face.source.path(), Some(file.as_path()));
    assert!(db.face("DocFont Precedence", "Regular").covers('a'), "outside the document the installed face stays");

    // Loading the folder again (another document beside it) shares the face, in a scope of its own.
    let again = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((again.faces, again.skipped.len()), (1, 0));
    assert_ne!(again.scope, r.scope);
    assert!(Arc::ptr_eq(&db.scoped(again.scope).face("DocFont Precedence", "Regular"), &face));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn document_fonts_add_to_the_installed_styles_of_their_family() {
    // #2619: the folder holds only the family's Light; its Regular and Bold are installed.
    const FAMILY: &str = "DocFont Partial";
    let root = temp_dir("partial");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let write = |path: PathBuf, names: &[(u16, &str)], weight: u16, c: char| {
        std::fs::write(path, with_table_u16(font_with_names(names, &[c]).unwrap(), b"OS/2", 4, weight).unwrap()).unwrap();
    };
    write(system.join("Partial-Regular.ttf"), &[(1, FAMILY), (2, "Regular")], 400, 'r');
    write(system.join("Partial-Bold.ttf"), &[(1, FAMILY), (2, "Bold")], 700, 'b');
    let light = folder.join("Partial-Light.ttf");
    write(light.clone(), &[(1, "DocFont Partial Light"), (2, "Regular"), (16, FAMILY), (17, "Light")], 300, 'l');

    let db = FontDb::with_font_dirs(vec![system]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.skipped.len()), (1, 0), "{:?}", r.skipped);
    let fonts = db.scoped(r.scope);
    for (style, c) in [("Regular", 'r'), ("Bold", 'b')] {
        let face = fonts.face(FAMILY, style);
        assert_eq!(face.style, style, "the installed {style}, not the document's Light");
        assert!(face.covers(c) && matches!(face.source, FontSource::Installed(_)), "{:?}", face.source);
        assert!(fonts.has_style(FAMILY, style));
    }
    let face = fonts.face(FAMILY, "Light");
    assert_eq!((face.style.as_str(), &face.source), ("Light", &FontSource::Document(light)));
    // A style neither has is the closest of all of them.
    assert_eq!(fonts.face(FAMILY, "Black").style, "Bold");
    assert_eq!(fonts.styles(FAMILY), ["Light", "Regular", "Bold"]);
    // Another document beside the folder, with the installed family loaded already.
    let again = db.scoped(db.load_document_fonts(&folder, &|_| Ok(())).scope);
    assert_eq!((again.face(FAMILY, "Regular").style.as_str(), again.face(FAMILY, "Light").style.as_str()), ("Regular", "Light"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn damaged_oversized_and_other_files_are_skipped() {
    let folder = temp_dir("skipped");
    write_font(&folder, "good.otf", "DocFont Good", &['g']);
    std::fs::write(folder.join("broken.ttf"), b"not a font at all").unwrap();
    // Sparse: takes no disk space, but its length is over the limit.
    std::fs::File::create(folder.join("huge.ttc")).unwrap().set_len(MAX_DOCUMENT_FONT_BYTES + 1).unwrap();
    std::fs::write(folder.join("readme.txt"), b"fonts for the brochure").unwrap();
    std::fs::create_dir_all(folder.join("nested.ttf")).unwrap();
    write_font(&folder.join("nested.ttf"), "inner.ttf", "DocFont Nested", &['n']);

    let db = FontDb::with_font_dirs(vec![]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!(r.faces, 1);
    assert!(db.scoped(r.scope).has_family("DocFont Good"));
    assert!(!db.has_family("DocFont Good"), "the document's alone");
    assert!(!db.scoped(r.scope).has_family("DocFont Nested"), "subfolders aren't read");
    assert_eq!(r.skipped.len(), 2, "{:?}", r.skipped);
    assert!(r.skipped.iter().any(|s| s.contains("broken.ttf")), "{:?}", r.skipped);
    assert!(r.skipped.iter().any(|s| s.contains("huge.ttc") && s.contains(&format!("{} MB", MAX_DOCUMENT_FONT_BYTES >> 20))), "{:?}", r.skipped);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_number_of_files_read_is_capped() {
    let folder = temp_dir("cap");
    for i in 0..MAX_DOCUMENT_FONT_FILES + 5 {
        std::fs::write(folder.join(format!("{i:04}.ttf")), b"junk").unwrap();
    }
    // Sorts after every junk file, so it is past the cap.
    write_font(&folder, "zz-real.ttf", "DocFont Past Cap", &['z']);

    let db = FontDb::with_font_dirs(vec![]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.scope), (0, 0));
    assert!(!db.scoped(r.scope).has_family("DocFont Past Cap"));
    assert_eq!(r.skipped.len(), MAX_DOCUMENT_FONT_FILES + 1, "one note for each file read, one for the rest");
    assert!(r.skipped.last().is_some_and(|s| s.contains("6 more") && s.contains("200")), "{:?}", r.skipped.last());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn large_cjk_collections_are_within_the_limit() {
    // macOS's Songti collection is 67 MB; full Noto/Source Han CJK collections are larger.
    let folder = temp_dir("cjk-size");
    std::fs::File::create(folder.join("cjk.ttc")).unwrap().set_len(200 << 20).unwrap();
    let r = FontDb::with_font_dirs(vec![]).load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
    assert!(!r.skipped[0].contains("larger than"), "skipped for not being a font, not for its size: {:?}", r.skipped);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_missing_folder_loads_nothing() {
    let db = FontDb::with_font_dirs(vec![]);
    let r = db.load_document_fonts(&std::env::temp_dir().join("dc-docfonts-no-such-folder").join(DOCUMENT_FONTS_FOLDER), &|_| Ok(()));
    assert_eq!((r.faces, r.scope, r.skipped.len()), (0, 0, 0));
}

#[test]
fn each_scope_sees_its_own_fonts_only() {
    const FAMILY: &str = "DocFont Scope";
    let (a, b) = (temp_dir("scope-a"), temp_dir("scope-b"));
    write_font(&a, "a.ttf", FAMILY, &['a']);
    write_font(&b, "b.ttf", FAMILY, &['b', '\u{E123}']);
    let db = FontDb::with_font_dirs(vec![]);
    let (ra, rb) = (db.load_document_fonts(&a, &|_| Ok(())), db.load_document_fonts(&b, &|_| Ok(())));
    let (in_a, in_b) = (db.scoped(ra.scope), db.scoped(rb.scope));

    assert!(in_a.face(FAMILY, "Regular").covers('a') && in_b.face(FAMILY, "Regular").covers('b'));
    assert!(in_a.families().iter().any(|f| f == FAMILY) && in_a.styles(FAMILY) == ["Regular"]);
    assert!(!db.has_family(FAMILY) && !db.families().iter().any(|f| f == FAMILY), "no document's fonts are shared");
    assert!(!db.scoped(0).has_family(FAMILY));
    // Fallback finds a character in the document's own fonts, never another document's.
    let exclude = in_a.face(FALLBACK_FAMILY, "Regular").id();
    assert!(in_a.fallback_for('\u{E123}', exclude, None).is_none());
    assert!(in_b.fallback_for('\u{E123}', exclude, None).is_some_and(|f| f.family == FAMILY));
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn a_closed_scope_finds_nothing_and_reopening_reuses_the_faces() {
    const FAMILY: &str = "DocFont Reopened";
    let folder = temp_dir("reopen");
    let file = write_font(&folder, "r.ttf", FAMILY, &['r']);
    let db = FontDb::with_font_dirs(vec![]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    let face = db.scoped(r.scope).face(FAMILY, "Regular");
    db.close_scope(r.scope);
    assert!(!db.scoped(r.scope).has_family(FAMILY), "closed");

    let again = db.load_document_fonts(&folder, &|_| Ok(()));
    assert!(Arc::ptr_eq(&db.scoped(again.scope).face(FAMILY, "Regular"), &face), "an unchanged file isn't read again");
    // A file changed since is read again.
    std::fs::write(&file, font_with(FAMILY, &['r', 's']).unwrap()).unwrap();
    let changed = db.load_document_fonts(&folder, &|_| Ok(()));
    let new_face = db.scoped(changed.scope).face(FAMILY, "Regular");
    assert!(new_face.covers('s') && new_face.id() != face.id());
    assert!(!db.scoped(again.scope).face(FAMILY, "Regular").covers('s'), "the document open before keeps what it opened with");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn restricted_licence_reads_the_embedding_bits() {
    let db = FontDb::with_font_dirs(vec![]);
    for (fs_type, restricted) in [(0x0000, false), (0x0002, true), (0x0006, false), (0x000A, false), (0x0008, false), (0x0302, true)] {
        let family = format!("DocFont Licence {fs_type:04x}");
        assert_eq!(db.add_font(with_fs_type(font_with(&family, &['l']).unwrap(), fs_type).unwrap()), 1);
        assert_eq!(db.face(&family, "Regular").restricted_licence(), restricted, "fsType {fs_type:#06x}");
    }
    assert!(!db.face(FALLBACK_FAMILY, "Regular").restricted_licence(), "the bundled fonts are OFL");
    assert_eq!(db.face(FALLBACK_FAMILY, "Regular").source, FontSource::Bundled);
}

#[test]
fn the_access_check_vets_the_folder_and_every_file_before_it_is_opened() {
    let folder = temp_dir("access");
    write_font(&folder, "kept.ttf", "DocFont Kept", &['k']);
    write_font(&folder, "refused.ttf", "DocFont Refused", &['r']);
    let db = FontDb::with_font_dirs(vec![]);
    let asked = std::sync::Mutex::new(Vec::new());
    let allow = |p: &Path| {
        asked.lock().unwrap().push(p.to_path_buf());
        if p.ends_with("refused.ttf") { Err("refused.ttf: outside the read root".to_string()) } else { Ok(()) }
    };
    let r = db.load_document_fonts(&folder, &allow);
    assert_eq!(r.faces, 1, "{:?}", r.skipped);
    assert_eq!(r.skipped, vec!["refused.ttf: outside the read root".to_string()]);
    let asked = asked.into_inner().unwrap();
    assert_eq!(asked.first().map(PathBuf::as_path), Some(folder.as_path()), "the folder is asked about first");
    assert!(asked.iter().any(|p| p.ends_with("kept.ttf")) && asked.iter().any(|p| p.ends_with("refused.ttf")));

    // A refused folder is not even listed.
    let r = db.load_document_fonts(&folder, &|_| Err("no".to_string()));
    assert_eq!((r.faces, r.scope, r.skipped), (0, 0, vec!["no".to_string()]));
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn optical_size_face_is_found_by_its_wws_names() {
    let folder = temp_dir("wws");
    let bytes = font_with_wws("DocFont Kepler", "Light Display", "DocFont Kepler Display", "Light", &['k']).unwrap();
    std::fs::write(folder.join("light-display.otf"), bytes).unwrap();
    let db = FontDb::with_font_dirs(vec![]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.skipped.len()), (1, 0), "{:?}", r.skipped);
    let fonts = db.scoped(r.scope);
    assert!(fonts.has_family("DocFont Kepler Display"), "the WWS family counts as available");
    assert_eq!(fonts.face("DocFont Kepler Display", "Light").style, "Light Display");
    // `font.list` checks the style against these: "Light" isn't a missing style.
    assert_eq!(fonts.styles("DocFont Kepler Display"), ["Light"]);
    // The typographic names still find it.
    assert!(fonts.has_family("DocFont Kepler"));
    assert_eq!(fonts.face("DocFont Kepler", "Light Display").style, "Light Display");
    assert_eq!(fonts.styles("DocFont Kepler"), ["Light Display"]);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_wws_family_that_is_also_the_legacy_family_finds_the_optical_size_face() {
    // Optical-size faces usually carry their WWS family as the legacy family (name ID 1) too.
    let folder = temp_dir("wws-legacy");
    let display =
        [(1, "DocFont Kepler Display"), (2, "Regular"), (16, "DocFont Kepler"), (17, "Light Display"), (21, "DocFont Kepler Display"), (22, "Light")];
    let text = [(1, "DocFont Kepler Light"), (2, "Regular"), (16, "DocFont Kepler"), (17, "Light")];
    std::fs::write(folder.join("light-display.otf"), font_with_names(&display, &['k']).unwrap()).unwrap();
    std::fs::write(folder.join("light.otf"), font_with_names(&text, &['k']).unwrap()).unwrap();
    let db = FontDb::with_font_dirs(vec![]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.skipped.len()), (2, 0), "{:?}", r.skipped);
    let fonts = db.scoped(r.scope);
    assert_eq!(fonts.face("DocFont Kepler Display", "Light").style, "Light Display", "the display face, not the text size");
    assert_eq!(fonts.styles("DocFont Kepler Display"), ["Light"]);
    assert!(fonts.has_style("DocFont Kepler Display", "Light"));
    // Axis settings on a static face aren't applied, so that style isn't there (#2672 review).
    assert!(!fonts.has_style("DocFont Kepler Display", "Light {wght:650}"));
    assert_eq!(fonts.face("DocFont Kepler", "Light").style, "Light");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn document_fonts_keep_the_installed_wws_styles_that_share_a_typographic_style() {
    // Both faces are "Regular" by their typographic names and differ only by their WWS style names:
    // the document's Light must not hide the installed Bold.
    const WWS_FAMILY: &str = "DocFont Opsz Display";
    let root = temp_dir("wws-partial");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let write = |path: PathBuf, wws_style: &str, weight: u16, c: char| {
        let names = [(1, WWS_FAMILY), (2, "Regular"), (16, "DocFont Opsz"), (17, "Regular"), (21, WWS_FAMILY), (22, wws_style)];
        std::fs::write(path, with_table_u16(font_with_names(&names, &[c]).unwrap(), b"OS/2", 4, weight).unwrap()).unwrap();
    };
    write(system.join("Opsz-Bold.ttf"), "Bold", 700, 'b');
    write(folder.join("Opsz-Light.ttf"), "Light", 300, 'l');

    let db = FontDb::with_font_dirs(vec![system]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.skipped.len()), (1, 0), "{:?}", r.skipped);
    let fonts = db.scoped(r.scope);
    let bold = fonts.face(WWS_FAMILY, "Bold");
    assert!(bold.covers('b') && matches!(bold.source, FontSource::Installed(_)), "{:?}", bold.source);
    assert!(fonts.face(WWS_FAMILY, "Light").covers('l'));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn typographic_subfamily_is_preferred_over_legacy_ribbi_style() {
    const FAMILY: &str = "DocFont Overpass";
    let root = temp_dir("typo-style");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();

    // Installed Regular face.
    std::fs::write(
        system.join("Overpass-Regular.ttf"),
        font_with_names(&[(1, FAMILY), (2, "Regular"), (6, "DocFontOverpass-Regular"), (16, FAMILY), (17, "Regular")], &['r']).unwrap(),
    )
    .unwrap();
    // Document fonts/ Medium face whose legacy nameID 2 is "Regular" while nameID 17 is "Medium".
    std::fs::write(
        folder.join("Overpass-Medium.ttf"),
        font_with_names(&[(1, FAMILY), (2, "Regular"), (6, "DocFontOverpass-Medium"), (16, FAMILY), (17, "Medium")], &['m']).unwrap(),
    )
    .unwrap();

    let db = FontDb::with_font_dirs(vec![system]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.skipped.len()), (1, 0), "{:?}", r.skipped);
    let fonts = db.scoped(r.scope);

    let regular = fonts.face(FAMILY, "Regular");
    assert_eq!(regular.style, "Regular");
    assert!(regular.covers('r') && matches!(regular.source, FontSource::Installed(_)));
    let medium = fonts.face(FAMILY, "Medium");
    assert_eq!(medium.style, "Medium");
    assert!(medium.covers('m') && matches!(medium.source, FontSource::Document(_)));
    assert_eq!(fonts.postscript_face("DocFontOverpass-Medium"), Some((FAMILY.to_string(), "Medium".to_string())));
    assert_eq!(fonts.postscript_face("DocFontOverpass-Regular"), Some((FAMILY.to_string(), "Regular".to_string())));

    // A "Roman" / "Book" face (weight 400, non-italic) keeps its legacy "Regular" alias.
    let roman_db = FontDb::with_font_dirs(vec![]);
    let roman = font_with_names(&[(1, "DocFont Roman"), (2, "Regular"), (16, "DocFont Roman"), (17, "Roman")], &['r']).unwrap();
    assert_eq!(roman_db.add_font(roman), 1);
    assert!(roman_db.scoped(0).has_style("DocFont Roman", "Regular"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_translated_legacy_style_name_still_finds_its_face() {
    const FAMILY: &str = "DocFont Gras";
    const MEDIUM: &str = "DocFont Moyen";
    let db = FontDb::with_font_dirs(vec![]);
    let english = |family: &'static str, legacy: &'static str, typographic: &'static str| {
        vec![(3, 1, 0x409, 1, family), (3, 1, 0x409, 2, legacy), (3, 1, 0x409, 16, family), (3, 1, 0x409, 17, typographic)]
    };
    let localized = |family: &'static str, legacy: &'static str, typographic: &'static str, french: &'static str, c: char| {
        // A French legacy subfamily (name ID 2) and no French typographic one (name ID 17).
        let mut records = english(family, legacy, typographic);
        records.push((3, 1, 0x40C, 2, french));
        with_names(&font_with(family, &[c]).unwrap(), &records).unwrap()
    };
    assert_eq!(db.add_font(with_names(&font_with(FAMILY, &['r']).unwrap(), &english(FAMILY, "Regular", "Regular")).unwrap()), 1);
    assert_eq!(db.add_font(localized(FAMILY, "Bold", "Bold", "Gras", 'b')), 1);
    let fonts = db.scoped(0);
    // English keywords can't read "Gras", but it translates the legacy "Bold" this face is.
    assert!(fonts.has_style(FAMILY, "Gras"));
    assert!(fonts.face(FAMILY, "Gras").covers('b'));

    // The legacy "Regular" of a Medium face is not its name, and neither is its translation.
    assert_eq!(db.add_font(localized(MEDIUM, "Regular", "Medium", "Normal", 'm')), 1);
    assert!(fonts.has_style(MEDIUM, "Medium"));
    assert!(!fonts.has_style(MEDIUM, "Regular") && !fonts.has_style(MEDIUM, "Normal"));
}

#[test]
fn a_subsetted_document_font_with_a_family_name_of_its_own_is_kept() {
    const OWN: &str = "DocFont SubsetOwnName";
    let root = temp_dir("pdf-subset-own-name");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();

    // The installed font has the subset's PostScript name, under another family name.
    std::fs::write(
        system.join("Installed-Regular.ttf"),
        font_with_names(&[(1, "DocFont SubsetInstalled"), (2, "Regular"), (6, "DocFontSubsetInstalled-Regular")], &['a', 'b']).unwrap(),
    )
    .unwrap();
    let subset = font_with_names(&[(1, OWN), (2, "Regular"), (6, "ZNIBYE+DocFontSubsetInstalled-Regular")], &['a']).unwrap();
    std::fs::write(folder.join("Subset.ttf"), &subset).unwrap();

    let db = FontDb::with_font_dirs(vec![system]);
    // Skipping it would leave the family the document names without a face, in either loader.
    for r in [db.load_document_fonts(&folder, &|_| Ok(())), db.load_document_font_files(vec![("Subset.ttf".to_string(), subset.clone())])] {
        assert_eq!(r.faces, 1, "{:?}", r.skipped);
        let face = db.scoped(r.scope).face(OWN, "Regular");
        assert!(face.family == OWN && matches!(face.source, FontSource::Document(_) | FontSource::DocumentContents(_)));
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pdf_subsetted_document_fonts_are_skipped_when_system_font_exists() {
    const FAMILY: &str = "DocFont Subset";
    let root = temp_dir("pdf-subset");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();

    std::fs::write(
        system.join("Subset-Regular.ttf"),
        font_with_names(&[(1, FAMILY), (2, "Regular"), (6, "DocFontSubset-Regular")], &['a', 'b']).unwrap(),
    )
    .unwrap();
    std::fs::write(
        folder.join("Subset-Sub.ttf"),
        font_with_names(&[(1, FAMILY), (2, "Regular"), (6, "ZNIBYE+DocFontSubset-Regular")], &['a']).unwrap(),
    )
    .unwrap();

    let db = FontDb::with_font_dirs(vec![system]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!((r.faces, r.scope), (0, 0), "subsetted face skipped when installed system font matches");
    assert!(r.skipped.iter().any(|s| s.contains("Subset-Sub.ttf")), "skipped subset should be recorded: {:?}", r.skipped);
    let face = db.scoped(r.scope).face(FAMILY, "Regular");
    assert!(face.covers('b') && matches!(face.source, FontSource::Installed(_)));

    // Without a matching system font, the subsetted face is still loaded, and its unprefixed
    // PostScript name resolves via postscript_face.
    let isolated = FontDb::with_font_dirs(vec![]);
    let r2 = isolated.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!(r2.faces, 1);
    assert!(isolated.scoped(r2.scope).face(FAMILY, "Regular").covers('a'));
    assert_eq!(isolated.scoped(r2.scope).postscript_face("DocFontSubset-Regular"), Some((FAMILY.to_string(), "Regular".to_string())),);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_wws_distinct_subsetted_document_font_is_kept() {
    const TYPO: &str = "DocFont SubsetWws";
    const WWS_TEXT: &str = "DocFont SubsetWws Text";
    const WWS_DISP: &str = "DocFont SubsetWws Display";
    let root = temp_dir("pdf-subset-wws");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();

    // Installed face has the same typographic family/style and unprefixed PS name, but a different WWS family.
    std::fs::write(
        system.join("Installed-Text.ttf"),
        font_with_names(
            &[(1, WWS_TEXT), (2, "Regular"), (6, "DocFontSubsetWws-Regular"), (16, TYPO), (17, "Regular"), (21, WWS_TEXT), (22, "Regular")],
            &['a', 'b'],
        )
        .unwrap(),
    )
    .unwrap();
    let subset = font_with_names(
        &[(1, WWS_DISP), (2, "Regular"), (6, "ZNIBYE+DocFontSubsetWws-Regular"), (16, TYPO), (17, "Regular"), (21, WWS_DISP), (22, "Regular")],
        &['a'],
    )
    .unwrap();
    std::fs::write(folder.join("Subset-Display.ttf"), &subset).unwrap();

    let db = FontDb::with_font_dirs(vec![system.clone()]);
    for r in [db.load_document_fonts(&folder, &|_| Ok(())), db.load_document_font_files(vec![("Subset-Display.ttf".to_string(), subset.clone())])] {
        assert_eq!(r.faces, 1, "WWS-distinct subset must be preserved: {:?}", r.skipped);
        let face = db.scoped(r.scope).face(WWS_DISP, "Regular");
        assert!(face.wws.as_ref().is_some_and(|(wf, _)| wf == WWS_DISP));
        assert!(matches!(face.source, FontSource::Document(_) | FontSource::DocumentContents(_)));
    }

    // When the installed fonts also have the subset's WWS family/style pair, it is skipped.
    std::fs::write(
        system.join("Installed-Display.ttf"),
        font_with_names(
            &[(1, WWS_DISP), (2, "Regular"), (6, "DocFontSubsetWws-Display"), (16, TYPO), (17, "Regular"), (21, WWS_DISP), (22, "Regular")],
            &['a', 'b'],
        )
        .unwrap(),
    )
    .unwrap();
    let db_with_display = FontDb::with_font_dirs(vec![system]);
    for r in [
        db_with_display.load_document_fonts(&folder, &|_| Ok(())),
        db_with_display.load_document_font_files(vec![("Subset-Display.ttf".to_string(), subset)]),
    ] {
        assert_eq!((r.faces, r.scope), (0, 0), "subset skipped when WWS pair also matches installed font");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn empty_glyf_contours_are_uncovered_for_visible_chars_and_covered_for_whitespace() {
    let db = FontDb::with_font_dirs(vec![]);
    // 'A' is mapped to Source Sans 3's empty space glyph (numberOfContours == 0); 'B' to 'X';
    // 'é' is a composite glyph (numberOfContours < 0) in Source Sans 3.
    let bytes = crate::testing::font_mapping("DocFont EmptyGlyf", &[(' ', ' '), ('A', ' '), ('B', 'X'), ('é', 'é')]).unwrap();
    assert_eq!(db.add_font(bytes), 1);
    let face = db.face("DocFont EmptyGlyf", "Regular");
    assert!(face.covers(' '), "whitespace legitimately has empty glyf contours");
    assert!(face.covers('B'), "non-empty simple glyf contour is covered");
    assert!(face.covers('é'), "composite glyf glyph is covered");
    assert!(!face.covers('A'), "visible char with empty glyf contour must trigger per-glyph fallback");
    let fallback = db.fallback_for('A', face.id(), None).expect("fallback covers 'A'");
    assert_ne!(fallback.id(), face.id());
    assert!(fallback.covers('A'));
}

#[test]
fn color_bitmap_fonts_and_default_ignorable_chars_remain_covered_with_empty_glyf() {
    let db = FontDb::with_font_dirs(vec![]);
    // Table-driven check for intentionally blank / format / default-ignorable code points
    // mapped to Source Sans 3's empty space glyph.
    let blank_chars = [
        '\u{00AD}',
        '\u{034F}',
        '\u{061C}',
        '\u{115F}',
        '\u{17B4}',
        '\u{180B}',
        '\u{180E}',
        '\u{180F}',
        '\u{200B}',
        '\u{200C}',
        '\u{200D}',
        '\u{200E}',
        '\u{202A}',
        '\u{2060}',
        '\u{2066}',
        '\u{206A}',
        '\u{2800}',
        '\u{3164}',
        '\u{FE0F}',
        '\u{FEFF}',
        '\u{FFA0}',
        '\u{1BCA0}',
        '\u{1D173}',
        '\u{E0001}',
        '\u{E0100}',
    ];
    let mut mapping: Vec<(char, char)> = blank_chars.iter().map(|&c| (c, ' ')).collect();
    mapping.push(('A', ' '));
    let plain = crate::testing::font_mapping("DocFont BlankChars", &mapping).unwrap();
    assert_eq!(db.add_font(plain.clone()), 1);
    let face = db.face("DocFont BlankChars", "Regular");
    for c in blank_chars {
        assert!(face.covers(c), "intentionally blank U+{:04X} must stay covered", u32::from(c));
    }
    assert!(!face.covers('A'));

    // With a COLR or sbix table, empty glyf outlines are legitimate (emoji/color/bitmap fonts).
    for tag in [*b"COLR", *b"sbix"] {
        let fam = format!("DocFont {}", std::str::from_utf8(&tag).unwrap());
        let base = crate::testing::font_mapping(&fam, &[('A', ' ')]).unwrap();
        let with_color = crate::testing::with_tables(&base, vec![(tag, vec![0; 16])]).unwrap();
        assert_eq!(db.add_font(with_color), 1);
        assert!(db.face(&fam, "Regular").covers('A'), "{fam} with empty glyf must remain covered");
    }

    // CFF/OTF font (no glyf/loca tables, CFF table present) remains covered.
    let cff_base = crate::testing::font_mapping("DocFont CFF", &[('A', 'X')]).unwrap();
    let no_glyf = crate::testing::without_table(&cff_base, *b"glyf").unwrap();
    let no_loca = crate::testing::without_table(&no_glyf, *b"loca").unwrap();
    let cff = crate::testing::with_tables(&no_loca, vec![(*b"CFF ", vec![1, 0, 4, 1])]).unwrap();
    assert_eq!(db.add_font(cff), 1);
    assert!(db.face("DocFont CFF", "Regular").covers('A'));
}

#[test]
fn variable_font_instance_postscript_name_matches_postscript_face() {
    let db = FontDb::with_font_dirs(vec![]);
    let base = crate::testing::font_with_names(
        &[(1, "DocFont VarPS"), (2, "Regular"), (6, "DocFontVarPS-Regular"), (256, "Weight"), (257, "Medium"), (258, "DocFontVarPS-Medium")],
        &['A'],
    )
    .unwrap();
    let var = crate::testing::with_fvar(&base, &[(*b"wght", 400.0, 400.0, 700.0, 256)], &[(257, Some(258), vec![500.0])]).unwrap();
    assert_eq!(db.add_font(var), 1);
    assert_eq!(db.postscript_face("DocFontVarPS-Medium"), Some(("DocFont VarPS".to_string(), "Medium".to_string())));
}

#[test]
fn exact_postscript_match_wins_over_subset_prefix_alias() {
    let root = temp_dir("exact-ps-over-subset");
    let system = root.join("system");
    let folder = root.join(DOCUMENT_FONTS_FOLDER);
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        system.join("ExactPS.ttf"),
        font_with_names(&[(1, "DocFont ExactPS"), (2, "Regular"), (6, "DocFontShared-PS")], &['a', 'b']).unwrap(),
    )
    .unwrap();
    std::fs::write(
        folder.join("SubsetPS.ttf"),
        font_with_names(&[(1, "DocFont SubsetPS"), (2, "Regular"), (6, "ABCDEF+DocFontShared-PS")], &['a']).unwrap(),
    )
    .unwrap();
    let db = FontDb::with_font_dirs(vec![system]);
    let r = db.load_document_fonts(&folder, &|_| Ok(()));
    assert_eq!(r.faces, 1);
    let fonts = db.scoped(r.scope);
    assert_eq!(fonts.postscript_face("DocFontShared-PS"), Some(("DocFont ExactPS".to_string(), "Regular".to_string())));
    let _ = std::fs::remove_dir_all(&root);
}
