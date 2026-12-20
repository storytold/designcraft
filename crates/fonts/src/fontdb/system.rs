#[cfg(not(target_arch = "wasm32"))]
use craft_font_catalog::{FaceInfo, Source};

#[cfg(not(target_arch = "wasm32"))]
use super::db::NEXT_SCOPE;
#[cfg(not(target_arch = "wasm32"))]
use super::document::unsupported_font_note;
#[cfg(not(target_arch = "wasm32"))]
use super::entries::Technology;
use super::face::FontFace;
#[cfg(not(target_arch = "wasm32"))]
use super::face::{
    DocumentFonts, FontBytes, FontSource, MAX_DOCUMENT_FONT_BYTES, MAX_DOCUMENT_FONT_FILES, MAX_DOCUMENT_FONTS_TOTAL, enumerate_faces, make_face,
};
#[cfg(not(target_arch = "wasm32"))]
use super::fallback::SYSTEM_FALLBACKS;
#[cfg(not(target_arch = "wasm32"))]
use super::names::{catalog_wws, has_catalog_wws_family, norm, norm_chars, same_face};
#[cfg(not(target_arch = "wasm32"))]
use super::{Arc, FontGroup, MetadataProvider, Ordering, PoisonError};
use super::{FontDb, ScopedFonts};

impl FontFace {
    /// When the font file was added (created, else last modified): the font menus' Show Recently
    /// Added. `None` for fonts without a file.
    pub fn added(&self) -> Option<std::time::SystemTime> {
        file_added(self.source.path()?)
    }
}

/// When the font file at `path` was added (created, else last modified): the Font menu's Recently
/// Added. `None` when it can't be read, and on the web.
pub fn file_added(path: &std::path::Path) -> Option<std::time::SystemTime> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let meta = std::fs::metadata(path).ok()?;
        meta.created().or_else(|_| meta.modified()).ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// A font file's size and the catalog's revision of it: what the fallback's coverage index of
/// the file is valid for.
#[cfg(not(target_arch = "wasm32"))]
pub(super) type FileStamp = (u64, Option<u64>);

/// The code points any face of a font file maps, as sorted inclusive ranges.
#[cfg(not(target_arch = "wasm32"))]
fn coverage_ranges(data: &[u8]) -> Vec<(u32, u32)> {
    // One bit per code point: memory stays fixed however many faces (or named instances of one face) map however much.
    let mut bits = vec![0u64; 0x110000 / 64];
    let mut last = None;
    for (i, _, _, _) in enumerate_faces(data) {
        if last.replace(i) == Some(i) {
            continue;
        }
        if let Ok(f) = skrifa::FontRef::from_index(data, i) {
            for (cp, _) in f.charmap().mappings() {
                if let Some(w) = bits.get_mut((cp / 64) as usize) {
                    *w |= 1u64 << (cp % 64);
                }
            }
        }
    }
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (wi, &w) in bits.iter().enumerate() {
        if w == 0 {
            continue;
        }
        for b in 0..64u32 {
            if (w >> b) & 1 == 0 {
                continue;
            }
            let cp = wi as u32 * 64 + b;
            match out.last_mut() {
                Some(last) if last.1 + 1 == cp => last.1 = cp,
                _ => out.push((cp, cp)),
            }
        }
    }
    out
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod coverage_tests {
    #[test]
    fn coverage_ranges_match_the_charmap() {
        let data = include_bytes!("../../../../assets/fonts/SourceSans3-Regular.ttf");
        let ranges = super::coverage_ranges(data);
        let f = skrifa::FontRef::new(data).unwrap();
        use skrifa::MetadataProvider as _;
        let in_ranges = |c: char| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&u32::from(c)));
        assert!(in_ranges('a') && !in_ranges('\u{10FFFE}'));
        for c in ['a', 'Z', 'é', '\u{4E2D}', '\u{1F600}'] {
            assert_eq!(in_ranges(c), f.charmap().map(c).is_some(), "{c:?}");
        }
        assert!(ranges.windows(2).all(|w| w[0].1 + 1 < w[1].0), "sorted and merged");
    }
}

/// What [`FontDb::reload_fonts`] did: the installed faces cataloged by the rescan, and the
/// installed font files that changed or were removed since they were read (their faces are read
/// again, from the new file, the next time they are looked up).
#[derive(Debug, Default, PartialEq)]
pub struct ReloadedFonts {
    pub cataloged: usize,
    pub changed: Vec<std::path::PathBuf>,
}

/// The installed faces of the catalog as one lookup reads them: its system, font store and app
/// folder faces (not the bundled or documents' faces it also lists), without the font store's
/// staging files.
#[cfg(not(target_arch = "wasm32"))]
pub(super) struct Installed<'a> {
    faces: Arc<[FaceInfo]>,
    db: &'a FontDb,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> Installed<'a> {
    /// The installed faces of `listed` (the catalog's faces).
    fn new(listed: Arc<[FaceInfo]>, db: &'a FontDb) -> Self {
        let faces = if listed.iter().any(|f| db.is_staged(f)) { listed.iter().filter_map(|f| db.installed_copy(f)).collect() } else { listed };
        Installed { faces, db }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &FaceInfo> + '_ {
        self.faces.iter().filter(|f| self.db.is_installed(f))
    }
}

/// The font store's `.staging` folders under `roots` (as given and, when it exists, as the
/// file system resolves it).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn staging_dirs(roots: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = roots.iter().map(|r| r.join(".staging")).collect();
    dirs.extend(roots.iter().filter_map(|r| std::fs::canonicalize(r.join(".staging")).ok()));
    dirs.sort();
    dirs.dedup();
    dirs
}

/// The group and native family name of face `index` of the font file at `path`, reading only its
/// table directory and the tables that classify it (`name`, `OS/2`, `meta`; `cmap` only for a font
/// that declares no language or code page): a font menu asks for hundreds of families, many of
/// them megabytes long. `None` for a file that can't be read so.
#[cfg(not(target_arch = "wasm32"))]
fn file_group(path: &std::path::Path, index: u32, family: &str) -> Option<(FontGroup, Option<String>)> {
    use std::io::{Read, Seek, SeekFrom};
    /// Caps on what a (possibly damaged) file can make the read take.
    const MAX_FACES: u32 = 256;
    const MAX_NAME_TABLE: u32 = 1 << 20;
    const MAX_SMALL_TABLE: u32 = 64 << 10;
    const MAX_CMAP: u32 = 4 << 20;
    let mut file = std::fs::File::open(path).ok()?;
    let mut read_at = |offset: u64, len: usize| -> Option<Vec<u8>> {
        let mut buf = vec![0; len];
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let head = read_at(0, 12)?;
    // A collection lists where each face's table directory starts.
    let start = if head.starts_with(b"ttcf") {
        if index >= be32(&head, 8)?.min(MAX_FACES) {
            return None;
        }
        be32(&read_at(12 + u64::from(index) * 4, 4)?, 0)?
    } else if index == 0 {
        0
    } else {
        return None;
    };
    let dir = read_at(start.into(), 12)?;
    let tables = u16::from_be_bytes(dir.get(4..6)?.try_into().ok()?) as usize;
    let records = read_at(u64::from(start) + 12, tables * 16)?;
    // Table `tag`, unless missing or over `max` bytes.
    let mut table = |tag: &[u8; 4], max: u32| -> Option<([u8; 4], Vec<u8>)> {
        let rec = records.as_chunks::<16>().0.iter().find(|r| r.starts_with(tag))?;
        let (offset, len) = (be32(rec, 8)?, be32(rec, 12)?);
        if len > max {
            return None;
        }
        Some((*tag, read_at(offset.into(), len as usize)?))
    };
    // A font holding just these tables, to read them as the font itself would.
    let mut found = vec![table(b"name", MAX_NAME_TABLE)?];
    found.extend(table(b"OS/2", MAX_SMALL_TABLE));
    found.extend(table(b"meta", MAX_SMALL_TABLE));
    let font = crate::group::sfnt(found.clone())?;
    let f = skrifa::FontRef::new(&font).ok()?;
    Some(match crate::group::declared_group(&f, family) {
        Some(g) => (g, crate::group::classify(&f, family).1),
        None => {
            found.extend(table(b"cmap", MAX_CMAP));
            let font = crate::group::sfnt(found)?;
            crate::group::classify(&skrifa::FontRef::new(&font).ok()?, family)
        }
    })
}

/// Whether a font file lies inside an application bundle (Microsoft Office's `DFonts`): fonts an
/// application ships for itself are not installed, so they come after installed ones.
#[cfg(not(target_arch = "wasm32"))]
fn bundled_in_app(path: &std::path::Path) -> bool {
    path.components().any(|c| c.as_os_str().to_str().is_some_and(|s| s.to_ascii_lowercase().ends_with(".app")))
}

/// The font folders [`FontDb::global`]'s catalog scans: craft-font-catalog's `font_dirs` for the
/// platform (on Linux and the BSDs also the Flatpak host folders, `~/.local/share/fonts`,
/// `$XDG_DATA_DIRS/*/fonts` and fontconfig's `<dir>` entries), the suite's font store, and
/// [`app_font_dirs`]. The font files the platform's font service lists outside these folders
/// (macOS, Windows) are read by the scan too. Empty on wasm.
pub fn system_font_dirs() -> Vec<std::path::PathBuf> {
    #[cfg(target_arch = "wasm32")]
    return Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let env = craft_font_catalog::FontEnv::from_process();
        let mut dirs = font_dirs_in(&env, host_data_home());
        dirs.extend(office_dirs(&env));
        dirs
    }
}

/// The folders DesignCraft adds to the shared catalog's own ([`craft_font_catalog::Catalog::set_app_dirs`]):
/// in a Flatpak the host's font store (see [`font_dirs_in`]), and Microsoft Office's fonts folders
/// on macOS and Windows. DesignCraft's own fonts folder joins them through
/// [`FontDb::set_app_fonts_dir`].
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn app_font_dirs() -> Vec<std::path::PathBuf> {
    let env = craft_font_catalog::FontEnv::from_process();
    host_store_in(&env, host_data_home()).into_iter().chain(office_dirs(&env)).collect()
}

/// The folders a database adds to its catalog's own: `base` (for [`FontDb::global`] the
/// [`app_font_dirs`]; for a test's database the folders it was given) and DesignCraft's own fonts
/// folder, `<settings folder>/Fonts`, when the app has named one.
#[derive(Debug, Default)]
pub(super) struct AppDirs {
    pub(super) base: Vec<std::path::PathBuf>,
    pub(super) fonts: Option<std::path::PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
fn host_data_home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOST_XDG_DATA_HOME").map(Into::into)
}

/// Microsoft Office's own fonts (Calibri, Cambria, Aptos, …), which other apps don't see. On macOS
/// Office bundles them inside each app; they are read in place from the first installed one (they
/// share the same set). On Windows they are the cloud fonts Office downloads
/// ([`craft_font_catalog::office_font_dirs`]).
#[cfg(not(target_arch = "wasm32"))]
fn office_dirs(env: &craft_font_catalog::FontEnv) -> Vec<std::path::PathBuf> {
    match env.os {
        craft_font_catalog::Os::MacOs => ["Microsoft Word", "Microsoft Excel", "Microsoft PowerPoint", "Microsoft Outlook"]
            .iter()
            .map(|app| std::path::PathBuf::from(format!("/Applications/{app}.app/Contents/Resources/DFonts")))
            .find(|p| p.is_dir())
            .into_iter()
            .collect(),
        craft_font_catalog::Os::Windows => craft_font_catalog::office_font_dirs(env),
        _ => Vec::new(),
    }
}

/// The font folders and the font store of the system `env` describes. In a Flatpak also the
/// host's font store: the sandbox's `XDG_DATA_HOME` is the app's own, and the host's store is
/// mounted at its host path (under `host_data_home`, the sandbox's `HOST_XDG_DATA_HOME`, else
/// `~/.local/share`). A `CRAFT_FONT_STORE` replaces both.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn font_dirs_in(env: &craft_font_catalog::FontEnv, host_data_home: Option<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let mut dirs = craft_font_catalog::font_dirs(env);
    dirs.extend(craft_font_catalog::font_store_dir(env));
    dirs.extend(host_store_in(env, host_data_home));
    dirs
}

/// The host's font store that [`font_dirs_in`] adds in a Flatpak, when the shared folders lack it.
#[cfg(not(target_arch = "wasm32"))]
fn host_store_in(env: &craft_font_catalog::FontEnv, host_data_home: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    if !env.flatpak || env.os != craft_font_catalog::Os::Unix || env.font_store.is_some() {
        return None;
    }
    let data = host_data_home.filter(|p| p.is_absolute()).or_else(|| env.home.as_ref().map(|h| h.join(".local/share")))?;
    let store = data.join("craft-fonts");
    let shared = craft_font_catalog::font_dirs(env).contains(&store) || craft_font_catalog::font_store_dir(env).as_ref() == Some(&store);
    (!shared).then_some(store)
}

impl FontDb {
    /// Run a test while the catalog's first scan is held (lookups on other threads that need it
    /// wait), then scan it with `font_dirs` among its folders. Returns `None` if this database was
    /// already cataloged.
    #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
    pub fn during_initial_catalog<T>(&self, font_dirs: Vec<std::path::PathBuf>, during: impl FnOnce() -> T) -> Option<T> {
        if self.catalog.is_ready() {
            return None;
        }
        let held = self.initial.write().unwrap_or_else(PoisonError::into_inner);
        let result = during();
        self.catalog.set_app_dirs(font_dirs);
        self.rescan();
        drop(held);
        Some(result)
    }

    /// Name DesignCraft's own fonts folder (`<settings folder>/Fonts`; `None`: there is none). Its
    /// fonts are installed for DesignCraft alone: faces read from it carry [`FontSource::App`] and
    /// are available to every document. The catalog reads it beside the folders it already adds,
    /// from its next scan on: the app names it at start, before the first scan, and fonts copied
    /// in later show after [`FontDb::reload_fonts`]. A missing folder is skipped, not created. The
    /// browser has no folders, so the web build names none.
    pub fn set_app_fonts_dir(&self, dir: Option<std::path::PathBuf>) {
        let mut dirs = self.app_dirs.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        dirs.fonts = dir;
        self.catalog.set_app_dirs(dirs.fonts.iter().chain(&dirs.base).cloned().collect());
    }

    /// DesignCraft's own fonts folder ([`FontDb::set_app_fonts_dir`]), whether or not it exists
    /// yet.
    pub fn app_fonts_dir(&self) -> Option<std::path::PathBuf> {
        self.app_dirs.read().unwrap_or_else(std::sync::PoisonError::into_inner).fonts.clone()
    }

    /// The source of an installed face read from the file at `path`: [`FontSource::App`] inside
    /// DesignCraft's fonts folder (as named, or as the file system resolves it), else
    /// [`FontSource::Installed`].
    #[cfg(not(target_arch = "wasm32"))]
    fn installed_source(&self, path: std::path::PathBuf) -> FontSource {
        if self.in_app_fonts_dir()(&path) { FontSource::App(path) } else { FontSource::Installed(path) }
    }

    /// Whether a path lies in DesignCraft's fonts folder, as named or as the file system resolves
    /// it: the folder is resolved once, for testing many paths.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn in_app_fonts_dir(&self) -> impl Fn(&std::path::Path) -> bool {
        let dir = self.app_fonts_dir();
        let real = dir.as_ref().and_then(|d| std::fs::canonicalize(d).ok());
        move |p| dir.as_ref().is_some_and(|d| p.starts_with(d)) || real.as_ref().is_some_and(|r| p.starts_with(r))
    }

    /// Wait while [`FontDb::during_initial_catalog`] holds the first scan (testing builds only).
    #[cfg(not(target_arch = "wasm32"))]
    fn wait_for_initial(&self) {
        #[cfg(feature = "testing")]
        drop(self.initial.read().unwrap_or_else(PoisonError::into_inner));
    }

    /// Is `c` one of the installed faces lookups read (see [`Installed`])?
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn is_installed(&self, c: &FaceInfo) -> bool {
        matches!(c.source, Source::System | Source::Store | Source::App) && c.scope().is_none() && c.path.is_some() && !self.is_staged(c)
    }

    /// Is `c`'s file in one of the font store's `.staging` folders?
    #[cfg(not(target_arch = "wasm32"))]
    fn is_staged(&self, c: &FaceInfo) -> bool {
        c.path.as_deref().is_some_and(|p| self.staging.iter().any(|s| p.starts_with(s)))
    }

    /// `c`, or for a face the catalog lists from a `.staging` folder (which it does not know of, and lists ahead of
    /// another file's copy of the same face) the first installed copy of it.
    #[cfg(not(target_arch = "wasm32"))]
    fn installed_copy(&self, c: &FaceInfo) -> Option<FaceInfo> {
        if self.is_staged(c) { self.catalog.versions(c).into_iter().find(|v| self.is_installed(v)) } else { Some(c.clone()) }
    }

    /// The installed faces, scanned first if they haven't been yet.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn read_catalog(&self) -> Installed<'_> {
        self.wait_for_initial();
        Installed::new(self.catalog.faces(), self)
    }

    /// Whether the installed fonts are cataloged: a lookup by family name won't wait for the
    /// scan (always true on wasm, which has none). See [`FontDb::scan_in_background`].
    pub fn system_fonts_cataloged(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        return true;
        #[cfg(not(target_arch = "wasm32"))]
        self.catalog.is_ready()
    }

    /// Catalog the installed fonts on a background thread, so the first lookup by family name
    /// (opening a file, the font menus) doesn't wait for the scan. A no-op once they are
    /// cataloged, and on wasm.
    pub fn scan_in_background(&'static self) {
        #[cfg(not(target_arch = "wasm32"))]
        if !self.catalog.is_ready() {
            // A failed spawn leaves the scan to the first lookup that needs it.
            let _ = std::thread::Builder::new().name("font-scan".into()).spawn(move || drop(self.read_catalog()));
        }
    }

    /// Scan the font folders again (fonts installed or removed since), cataloging the faces
    /// found (native only). Font data is loaded when a cataloged family is first resolved.
    /// Returns the number of installed faces cataloged.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_system_fonts(&self) -> usize {
        self.wait_for_initial();
        self.rescan()
    }

    /// [`FontDb::load_system_fonts`] without waiting for a held first scan.
    #[cfg(not(target_arch = "wasm32"))]
    fn rescan(&self) -> usize {
        self.catalog.rescan();
        // Retry characters and CJK chain families that newly installed fonts can now cover.
        let mut sys = self.sys.lock().unwrap_or_else(PoisonError::into_inner);
        sys.generation = sys.generation.wrapping_add(1);
        sys.misses.clear();
        sys.chain_tried.clear();
        sys.coverage.clear();
        sys.coverage_ranges = 0;
        drop(sys);
        // Styles installed since their family was loaded can now be found (#2617).
        self.styles_tried.write().unwrap_or_else(PoisonError::into_inner).clear();
        // A variable font counts once, as its default style, whatever named instances it has.
        let count = Installed::new(self.catalog.faces(), self).iter().filter(|f| f.variations.is_empty()).count();
        log::debug!("cataloged {count} system font faces");
        count
    }

    /// Fonts installed, changed or removed since they were read (#328): scan the font folders
    /// again (see [`FontDb::load_system_fonts`]), then let go of the shared faces whose installed
    /// file changed (length or modification time, as the catalog read it) or is gone, so the next
    /// lookup reads the file as it is now, or finds the font missing. What was composed with the
    /// old faces must be composed again. Faces are never freed (see [`FaceRef`]): each reload of
    /// a changed file keeps the old copy. Bundled, added and document fonts are left alone.
    /// Nothing to do on wasm.
    pub fn reload_fonts(&self) -> ReloadedFonts {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Rescan first: a lookup after the faces are dropped finds the new files.
            let cataloged = self.load_system_fonts();
            // Every version of every installed face, not only those lookups list first.
            let now: std::collections::HashMap<std::path::PathBuf, Option<u64>> = self
                .catalog
                .scanned_faces()
                .into_iter()
                .filter(|f| self.is_installed(f))
                .filter_map(|f| Some((f.path.clone()?, f.file_revision())))
                .collect();
            let changed: Vec<std::path::PathBuf> = {
                let mut files = self.installed_files.lock().unwrap_or_else(PoisonError::into_inner);
                let mut changed: Vec<_> = files.iter().filter(|(p, revision)| now.get(*p) != Some(*revision)).map(|(p, _)| p.clone()).collect();
                changed.sort();
                for p in &changed {
                    files.remove(p);
                }
                changed
            };
            if !changed.is_empty() {
                let stale = |f: &FontFace| matches!(&f.source, FontSource::Installed(p) | FontSource::App(p) if changed.contains(p));
                let mut dropped = std::collections::HashSet::new();
                self.faces.write().unwrap_or_else(PoisonError::into_inner).retain(|f| {
                    let keep = !stale(f);
                    if !keep {
                        dropped.insert(f.id);
                    }
                    keep
                });
                self.instances.write().unwrap_or_else(PoisonError::into_inner).retain(|(base, _), f| !dropped.contains(base) && !stale(f));
                self.outlines.lock().unwrap_or_else(PoisonError::into_inner).retain(|(face, _), _| !dropped.contains(face));
                log::debug!("reloading {} changed font files ({} faces)", changed.len(), dropped.len());
            }
            ReloadedFonts { cataloged, changed }
        }
        #[cfg(target_arch = "wasm32")]
        ReloadedFonts::default()
    }

    /// The bytes of the installed face `c`'s font file (or suitcase font), shared with the
    /// catalog, noting the catalog's revision of the file.
    #[cfg(not(target_arch = "wasm32"))]
    fn read_installed(&self, c: &FaceInfo) -> Option<Arc<[u8]>> {
        let path = c.path.clone()?;
        let data = self.catalog.load(c).ok()?;
        self.installed_files.lock().unwrap_or_else(PoisonError::into_inner).insert(path, c.file_revision());
        Some(data.bytes)
    }

    /// Is the installed font file at `path` read into the shared fonts?
    #[cfg(not(target_arch = "wasm32"))]
    fn is_read(&self, path: &std::path::Path) -> bool {
        self.installed_files.lock().unwrap_or_else(PoisonError::into_inner).contains_key(path)
    }

    /// The installed faces of `family`, by its typographic family name, else (no face has that
    /// one) by its WWS family name.
    #[cfg(not(target_arch = "wasm32"))]
    fn installed_family(&self, family: &str) -> Vec<FaceInfo> {
        self.wait_for_initial();
        let faces: Vec<FaceInfo> = self
            .catalog
            .styles(family)
            .iter()
            .filter_map(|c| self.installed_copy(c))
            .filter(|c| self.is_installed(c) && c.family.eq_ignore_ascii_case(family))
            .collect();
        if !faces.is_empty() {
            return faces;
        }
        self.read_catalog().iter().filter(|c| has_catalog_wws_family(c, family)).cloned().collect()
    }

    /// `faces` and every other installed copy of them, in the order they are tried when several
    /// hold the same family and style: the catalog's (the font store's copy first), with the copies
    /// in the folders DesignCraft adds (its own fonts folder, Office's) after the system's, and
    /// fonts bundled in applications last.
    #[cfg(not(target_arch = "wasm32"))]
    fn with_versions(&self, faces: &[FaceInfo]) -> Vec<FaceInfo> {
        let mut all: Vec<FaceInfo> = faces
            .iter()
            .flat_map(|f| {
                let versions = self.catalog.versions(f);
                if versions.is_empty() { vec![f.clone()] } else { versions }
            })
            .filter(|f| self.is_installed(f))
            .collect();
        all.sort_by_key(|f| (f.path.as_deref().is_some_and(bundled_in_app), f.source == Source::App));
        all
    }

    /// The shared faces of the font files holding `faces`, read in their order (each file once),
    /// leaving out a face (family, style and PostScript name) already loaded or given by an earlier
    /// file. Each of `faces` is taken from its own file before the other faces those files hold, so
    /// a collection read for one style doesn't stand in for the copy of another style listed ahead
    /// of the collection's (the font store's, say).
    #[cfg(not(target_arch = "wasm32"))]
    fn read_files(&self, faces: &[FaceInfo]) -> Vec<FontFace> {
        // Each file read, with the faces it holds that aren't taken yet.
        let mut files: Vec<(Arc<[u8]>, Vec<Option<FontFace>>)> = Vec::new();
        // The file of each of `faces` that was read.
        let mut asked: Vec<(usize, &FaceInfo)> = Vec::new();
        for c in faces {
            let Some(path) = c.path.clone() else { continue };
            let Some(bytes) = self.read_installed(c) else { continue };
            // The faces of one file load together, also when several of them are asked for.
            let file = match files.iter().position(|(r, _)| Arc::ptr_eq(r, &bytes)) {
                Some(file) => file,
                None => {
                    let held = self.new_faces_in(FontBytes::Shared(bytes.clone()), self.installed_source(path)).into_iter().map(Some).collect();
                    files.push((bytes, held));
                    files.len() - 1
                }
            };
            asked.push((file, c));
        }
        let mut out: Vec<FontFace> = Vec::new();
        let mut keep = |f: FontFace| {
            if !out.iter().any(|o| same_face(o, &f)) {
                out.push(f);
            }
        };
        for (file, c) in asked {
            let held = files.get_mut(file).map(|(_, held)| held.as_mut_slice()).unwrap_or_default();
            let own = held
                .iter_mut()
                .find(|f| f.as_ref().is_some_and(|f| f.family.eq_ignore_ascii_case(&c.family) && f.style.eq_ignore_ascii_case(&c.style)));
            if let Some(f) = own.and_then(Option::take) {
                keep(f);
            }
        }
        for f in files.into_iter().flat_map(|(_, held)| held).flatten() {
            keep(f);
        }
        out
    }

    /// Load the files of the installed `family`. Returns whether any face was added.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn load_cataloged(&self, family: &str) -> bool {
        let faces = self.with_versions(&self.installed_family(family));
        // The whole family arrives at once (see `insert_faces`).
        let faces = self.read_files(&faces);
        self.insert_faces(faces) > 0
    }

    /// Load the installed files that hold `style` of `family` (by its typographic or WWS names),
    /// for a family loaded before that style was installed (#2617). Returns whether any face was
    /// added.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn load_cataloged_style(&self, family: &str, style: &str) -> bool {
        // This optional exact-style upgrade must not make an already-loaded family wait for
        // startup discovery; the first scan may find it later.
        if !self.system_fonts_cataloged() {
            return false;
        }
        // `ScopedFonts` has already resolved the canonical family name. On a cached miss,
        // borrow that key and normalize style characters lazily, with shared read access.
        if self
            .styles_tried
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(family)
            .is_some_and(|styles| styles.iter().any(|tried| tried.chars().eq(norm_chars(style))))
        {
            return false;
        }
        let ns = norm(style);
        let named = |c: &FaceInfo| {
            (c.family.eq_ignore_ascii_case(family) && norm(&c.style) == ns)
                || catalog_wws(c).is_some_and(|(wf, ws)| wf.eq_ignore_ascii_case(family) && norm(ws) == ns)
        };
        let faces: Vec<FaceInfo> = {
            // Held while the catalog is read: a rescan clears it only after its catalog is in.
            let mut tried = self.styles_tried.write().unwrap_or_else(PoisonError::into_inner);
            let styles = tried.entry(family.to_string()).or_default();
            if styles.contains(&ns) {
                return false;
            }
            styles.push(ns.clone());
            self.installed_family(family).into_iter().filter(|c| named(c)).collect()
        };
        // A file read already has given what it holds.
        let faces: Vec<FaceInfo> = self.with_versions(&faces).into_iter().filter(|c| c.path.as_deref().is_some_and(|p| !self.is_read(p))).collect();
        if faces.is_empty() {
            return false;
        }
        let faces = self.read_files(&faces);
        self.insert_faces(faces) > 0
    }

    /// Load the installed files of `family` in `technology` not read yet: a format suffix asks for
    /// them when another copy of the family (a bundled one) is loaded. Returns whether any face was
    /// added.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn load_cataloged_technology(&self, family: &str, technology: Technology) -> bool {
        if !self.system_fonts_cataloged() {
            return false;
        }
        let faces: Vec<FaceInfo> = self.installed_family(family).into_iter().filter(|c| Technology::of_info(c) == technology).collect();
        if faces.is_empty() {
            return false;
        }
        let faces: Vec<FaceInfo> = self.with_versions(&faces).into_iter().filter(|c| c.path.as_deref().is_some_and(|p| !self.is_read(p))).collect();
        if faces.is_empty() {
            return false;
        }
        let faces = self.read_files(&faces);
        self.insert_faces(faces) > 0
    }

    /// The font menu group and native family name of the installed face `c`, read from its file
    /// once (Western for a file that can't be read so).
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn catalog_group(&self, c: &FaceInfo) -> (FontGroup, Option<String>) {
        let Some(path) = c.path.clone() else { return (FontGroup::default(), None) };
        let key = (path, c.index);
        let revision = c.file_revision();
        if let Some((r, group, native)) = self.groups.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
            && *r == revision
        {
            return (*group, native.clone());
        }
        let (group, native) = file_group(&key.0, c.index, &c.family).unwrap_or_default();
        self.groups.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (revision, group, native.clone()));
        (group, native)
    }

    /// Load the font files (.ttf, .otf, .ttc, .otc; not in subfolders) of a document's `Document
    /// Fonts` folder under a new scope, for that document alone: looked up through
    /// [`FontDb::scoped`], they come before the shared faces of the same family and style, until
    /// [`FontDb::close_scope`]. A file loaded before and unchanged since (same length and
    /// modification time) isn't read again: its faces are shared. The files are untrusted: past
    /// [`MAX_DOCUMENT_FONT_FILES`] (in name order), files over [`MAX_DOCUMENT_FONT_BYTES`] or past
    /// [`MAX_DOCUMENT_FONTS_TOTAL`] in all, and files that aren't fonts are skipped with a note, as
    /// are fonts in a format document fonts can't use (`.pfb`, `.woff2`, …; other files are
    /// ignored). A missing folder loads nothing (scope 0).
    ///
    /// The folder is named by a document, so this crate does not trust it: `allow` (`Ok`, or why a
    /// path may not be read) is asked about
    /// the folder and about every font file in it before either is opened, and a path it refuses
    /// is skipped with its message (the engine passes its automation-root check; a host with no
    /// roots passes `&|_| Ok(())`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_document_fonts(&self, folder: &std::path::Path, allow: &dyn Fn(&std::path::Path) -> Result<(), String>) -> DocumentFonts {
        let mut out = DocumentFonts::default();
        if let Err(why) = allow(folder) {
            out.skipped.push(why);
            return out;
        }
        let Ok(entries) = std::fs::read_dir(folder) else { return out };
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        let mut unsupported: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(std::ffi::OsStr::to_str).map(str::to_ascii_lowercase);
            if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc" | "otc")) {
                // Named from the listing alone: the file itself isn't opened.
                if !entry.file_type().is_ok_and(|t| t.is_dir())
                    && let Some(note) = unsupported_font_note(&entry.file_name().to_string_lossy())
                {
                    unsupported.push(note);
                }
                continue;
            }
            // Each file is vetted before it is touched at all, a link out of the folder included.
            match allow(&path) {
                Ok(()) if path.is_file() => files.push(path),
                Ok(()) => {}
                Err(why) => out.skipped.push(why),
            }
        }
        unsupported.sort();
        out.skipped.extend(unsupported);
        files.sort();
        let mut total = 0u64;
        let mut own: Vec<Arc<FontFace>> = Vec::new();
        // The files that gave faces, for the catalog's view of the document.
        let mut used: Vec<&std::path::Path> = Vec::new();
        for (n, path) in files.iter().enumerate() {
            if n == MAX_DOCUMENT_FONT_FILES {
                out.skipped.push(format!("{} more font files not loaded (at most {MAX_DOCUMENT_FONT_FILES} are)", files.len() - n));
                break;
            }
            let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            // The listed length skips oversized files unread.
            let meta = std::fs::metadata(path).ok();
            let listed = meta.as_ref().map_or(0, std::fs::Metadata::len);
            let faces = if listed > MAX_DOCUMENT_FONT_BYTES {
                Err(too_large())
            } else if total.saturating_add(listed) > MAX_DOCUMENT_FONTS_TOTAL {
                Err(over_total())
            } else {
                let modified = meta.and_then(|m| m.modified().ok());
                self.document_file(path, listed, modified, MAX_DOCUMENT_FONTS_TOTAL.saturating_sub(total))
            };
            match faces {
                Err(r) => out.skipped.push(format!("{name}: {r}")),
                Ok((faces, len)) => {
                    total = total.saturating_add(len);
                    used.push(path);
                    // A face the folder already gave stays with its first file.
                    for f in faces {
                        if !own.iter().any(|o| same_face(o, &f)) {
                            own.push(f);
                        }
                    }
                }
            }
        }
        for s in &out.skipped {
            log::warn!("{}: {s}", folder.display());
        }
        if !own.is_empty() {
            out.scope = NEXT_SCOPE.fetch_add(1, Ordering::Relaxed);
            out.faces = own.len();
            self.scopes.write().unwrap_or_else(PoisonError::into_inner).insert(out.scope, own.into());
            let listed = self.catalog.new_scope();
            for path in used {
                // The catalog's list only shows the fonts; lookups use the faces loaded above.
                if let Err(e) = self.catalog.add_scoped_file(listed, path, Source::Document, &Self::document_limits()) {
                    log::warn!("{}: not listed in the font menus: {e}", path.display());
                }
            }
            self.catalog_scopes.write().unwrap_or_else(PoisonError::into_inner).insert(out.scope, listed);
        }
        out
    }

    /// The faces of the document font file at `path` (`listed` bytes long, modified at
    /// `modified`): those read before if it hasn't changed since, else read now, within `room`
    /// bytes of the folder's total → (faces, bytes), or why the file is skipped.
    #[cfg(not(target_arch = "wasm32"))]
    fn document_file(
        &self,
        path: &std::path::Path,
        listed: u64,
        modified: Option<std::time::SystemTime>,
        room: u64,
    ) -> Result<(Vec<Arc<FontFace>>, u64), String> {
        use std::io::Read;
        if let Some((len, m, faces)) = self.document_files.lock().unwrap_or_else(PoisonError::into_inner).get(path)
            && (*len, *m) == (listed, modified)
        {
            return Ok((faces.clone(), listed));
        }
        // One byte past the limit catches a file that grew since it was listed.
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_DOCUMENT_FONT_BYTES + 1).read_to_end(&mut data))
            .map_err(|e| format!("can't be read ({e})"))?;
        let len = data.len() as u64;
        if len > MAX_DOCUMENT_FONT_BYTES {
            return Err(too_large());
        }
        if listed.max(len) > room {
            return Err(over_total());
        }
        let data = Arc::new(data);
        let faces: Vec<Arc<FontFace>> = enumerate_faces(&data)
            .into_iter()
            .filter_map(|(i, family, style, coords)| {
                make_face(FontBytes::Owned(data.clone()), FontSource::Document(path.to_path_buf()), i, family, style, coords)
            })
            .map(Arc::new)
            .collect();
        if faces.is_empty() {
            return Err("not a font DesignCraft can read".into());
        }
        self.document_files.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_path_buf(), (listed, modified, faces.clone()));
        Ok((faces, len))
    }

    /// Load a system font covering `c` (preferred fallback families first, then any cataloged
    /// file under 40 MB). Returns true if one was loaded. Misses are remembered.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn system_fallback(&self, c: char) -> bool {
        if c.is_control() || c.is_whitespace() {
            return false;
        }
        let generation = {
            let sys = self.sys.lock().unwrap_or_else(PoisonError::into_inner);
            if !sys.enabled || sys.misses.contains(&c) {
                return false;
            }
            sys.generation
        };
        let covered = |db: &FontDb| db.read_faces().iter().any(|f| f.covers(c));
        for fam in SYSTEM_FALLBACKS {
            if !self.is_loaded(fam) && self.read_catalog().iter().any(|f| f.family.eq_ignore_ascii_case(fam)) {
                self.load_cataloged(fam);
                if covered(self) {
                    return true;
                }
            }
        }
        // One face per file, every copy of a face included: another file's may cover what the
        // listed one lacks. Installed files come before those bundled in applications.
        let mut files: Vec<FaceInfo> = Vec::new();
        {
            let listed: Vec<FaceInfo> = self.read_catalog().iter().cloned().collect();
            let mut seen = std::collections::HashSet::new();
            for f in self.with_versions(&listed) {
                if f.path.as_ref().is_some_and(|p| seen.insert(p.clone())) {
                    files.push(f);
                }
            }
        }
        #[cfg(all(test, target_os = "linux"))]
        {
            let hook = self.fallback_snapshot_hook.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(hook) = hook {
                let _ = hook.reached.send(());
                hook.resume.wait();
            }
        }
        for f in files {
            let Some(p) = f.path.clone() else { continue };
            let Some(stamp) = f.file_bytes.filter(|b| *b <= 40 << 20).map(|b| (b, f.file_revision())) else { continue };
            let cached =
                self.sys.lock().unwrap_or_else(PoisonError::into_inner).coverage.get(&p).filter(|(s, _)| *s == stamp).map(|(_, r)| r.clone());
            let mut data = None;
            let ranges = match cached {
                Some(r) => r,
                None => {
                    let Ok(d) = self.catalog.load(&f) else { continue };
                    let r = Arc::new(coverage_ranges(&d.bytes));
                    let mut sys = self.sys.lock().unwrap_or_else(PoisonError::into_inner);
                    if sys.coverage_ranges + r.len() <= super::fallback::MAX_COVERAGE_RANGES {
                        sys.coverage_ranges += r.len();
                        if let Some((_, old)) = sys.coverage.insert(p.clone(), (stamp, r.clone())) {
                            sys.coverage_ranges -= old.len();
                        }
                    }
                    data = Some(d.bytes);
                    r
                }
            };
            let cp = u32::from(c);
            if !ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&cp)) {
                continue;
            }
            let Some(data) = data.or_else(|| self.catalog.load(&f).ok().map(|d| d.bytes)) else { continue };
            self.installed_files.lock().unwrap_or_else(PoisonError::into_inner).insert(p.clone(), f.file_revision());
            let faces = self.new_faces_in(FontBytes::Shared(data), self.installed_source(p));
            if self.insert_faces(faces) > 0 && covered(self) {
                return true;
            }
        }
        let mut sys = self.sys.lock().unwrap_or_else(PoisonError::into_inner);
        if sys.generation == generation {
            sys.misses.insert(c);
        }
        false
    }
}

impl ScopedFonts<'_> {
    /// `family`'s kind (format, class, PANOSE) and when its file was added, read from its Regular
    /// face (else its first), for the font menus' filters, which look at every family. A face
    /// already loaded is asked; an installed family that isn't loaded is read from its file, which
    /// is then let go rather than kept loaded. None for an unknown family or an unreadable file.
    pub fn family_kind(&self, family: &str) -> Option<(crate::kind::FaceKind, Option<std::time::SystemTime>)> {
        let styles = self.styles(family);
        let style = styles.iter().find(|s| *s == "Regular").or(styles.first())?.clone();
        if self.own().iter().chain(self.db.read_faces().iter()).any(|f| f.family.eq_ignore_ascii_case(family)) {
            let f = self.find(family, &style)?;
            return Some((f.kind(), f.added()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let entry = {
                let cat = self.db.read_catalog();
                let of_family = |c: &&FaceInfo| c.family.eq_ignore_ascii_case(family);
                let entry = cat.iter().filter(of_family).find(|c| norm(&c.style) == norm(&style)).or_else(|| cat.iter().find(of_family));
                entry.cloned()?
            };
            if entry.file_bytes.is_some_and(|b| b > MAX_DOCUMENT_FONT_BYTES) {
                return None;
            }
            let path = entry.path.clone()?;
            let data = self.db.catalog.load(&entry).ok()?.bytes;
            let found = enumerate_faces(&data);
            let pick = found
                .iter()
                .find(|(_, f, st, _)| f.eq_ignore_ascii_case(family) && norm(st) == norm(&style))
                .or_else(|| found.iter().find(|(_, f, _, _)| f.eq_ignore_ascii_case(family)))?
                .clone();
            let (index, fam, st, coords) = pick;
            let face = make_face(FontBytes::Shared(data), self.db.installed_source(path), index, fam, st, coords)?;
            Some((face.kind(), face.added()))
        }
        #[cfg(target_arch = "wasm32")]
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn too_large() -> String {
    format!("larger than {} MB", MAX_DOCUMENT_FONT_BYTES >> 20)
}

#[cfg(not(target_arch = "wasm32"))]
fn over_total() -> String {
    format!("over the {} MB the folder's fonts may take in all", MAX_DOCUMENT_FONTS_TOTAL >> 20)
}
