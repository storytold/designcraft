//! Font database: bundled OFL fonts, user fonts, the installed system fonts (cataloged the first
//! time a lookup needs them, native only), outline cache.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use kurbo::BezPath;
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::FileRef;
use skrifa::string::StringId;
use skrifa::{GlyphId, MetadataProvider};

use craft_font_catalog::{Catalog, ScopeId};

use crate::group::{FamilyInfo, FontGroup};

impl FontSource {
    /// The font file, if the face was loaded from one.
    pub fn path(&self) -> Option<&std::path::Path> {
        match self {
            FontSource::Installed(p) | FontSource::App(p) | FontSource::Document(p) => Some(p),
            FontSource::Bundled | FontSource::Memory | FontSource::DocumentContents(_) => None,
        }
    }
}

impl FaceRef {
    /// The handle for a loaded face (memoised per face).
    pub fn of(face: &Arc<FontFace>) -> FaceRef {
        static LEAKED: RwLock<Vec<Option<&FontFace>>> = RwLock::new(Vec::new());
        let id = face.id as usize;
        if let Some(Some(f)) = LEAKED.read().unwrap_or_else(PoisonError::into_inner).get(id) {
            return FaceRef(f);
        }
        let mut w = LEAKED.write().unwrap_or_else(PoisonError::into_inner);
        if w.len() <= id {
            w.resize(id + 1, None);
        }
        let f: &'static FontFace = w[id].unwrap_or_else(|| {
            let keep: &'static Arc<FontFace> = Box::leak(Box::new(face.clone()));
            keep
        });
        w[id] = Some(f);
        FaceRef(f)
    }
    pub fn get(self) -> &'static FontFace {
        self.0
    }
}

impl std::ops::Deref for FaceRef {
    type Target = FontFace;
    fn deref(&self) -> &FontFace {
        self.0
    }
}

impl std::fmt::Debug for FaceRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl PartialEq for FaceRef {
    fn eq(&self, o: &FaceRef) -> bool {
        self.0.id == o.0.id
    }
}

impl std::fmt::Debug for FontFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FontFace({} {})", self.family, self.style)
    }
}

/// Process-wide font database: the fonts every document shares (bundled, installed, added), and
/// each open document's own fonts under its scope (see [`FontDb::scoped`]). The installed fonts
/// come from a [`Catalog`] (the process's for [`FontDb::global`]), which also lists the bundled
/// faces and each document's own fonts for the font picker.
pub struct FontDb {
    faces: RwLock<Vec<Arc<FontFace>>>,
    /// Each open document's fonts (its `Document Fonts` folder), by scope.
    scopes: RwLock<HashMap<u32, Arc<[Arc<FontFace>]>>>,
    /// The catalog scope each document scope's fonts are listed under ([`ScopedFonts::catalog_view`]).
    catalog_scopes: RwLock<HashMap<u32, ScopeId>>,
    /// The document font files read, by path: (length, modification time, faces). A document
    /// opened again finds its unchanged files here instead of reading them again.
    #[cfg(not(target_arch = "wasm32"))]
    document_files: Mutex<HashMap<std::path::PathBuf, (u64, Option<std::time::SystemTime>, Vec<Arc<FontFace>>)>>,
    /// Variable font instances (`Style {wght:650}`), made on first use, by base face and style.
    instances: RwLock<HashMap<(u32, String), Arc<FontFace>>>,
    outlines: Mutex<HashMap<(u32, u32), Arc<BezPath>>>,
    /// The installed fonts (scanned on the first lookup that needs them, or ahead of time by
    /// [`FontDb::scan_in_background`]), the bundled faces and the documents' own fonts.
    catalog: Arc<Catalog>,
    /// The font store's `.staging` folders under the folders the catalog scans: files the store is
    /// still installing, or left by an interrupted install, which are not installed fonts.
    #[cfg(not(target_arch = "wasm32"))]
    staging: Vec<std::path::PathBuf>,
    /// The folders this database adds to the catalog's own, DesignCraft's fonts folder among them.
    app_dirs: RwLock<system::AppDirs>,
    /// Each installed font file read into the shared fonts, with the catalog's revision of it when
    /// it was read: [`FontDb::reload_fonts`] reads again the files that changed since.
    #[cfg(not(target_arch = "wasm32"))]
    installed_files: Mutex<HashMap<std::path::PathBuf, Option<u64>>>,
    /// Styles already looked for in the catalog, by canonical family name, because the loaded
    /// faces lack them. Cached misses share read access and compare normalized styles without
    /// allocating. A rescan clears these attempts (see [`FontDb::load_cataloged_style`]).
    #[cfg(not(target_arch = "wasm32"))]
    styles_tried: RwLock<HashMap<String, Vec<String>>>,
    /// The font menu group and native family name of installed faces, read from their files on
    /// first use, by (path, face index), with the file's revision then.
    #[cfg(not(target_arch = "wasm32"))]
    groups: Mutex<HashMap<(std::path::PathBuf, u32), (Option<u64>, FontGroup, Option<String>)>>,
    /// Held by [`FontDb::during_initial_catalog`] while its test runs: the first scan waits.
    #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
    initial: RwLock<()>,
    /// System fallback state: enabled, and characters no system font covers.
    #[cfg(not(target_arch = "wasm32"))]
    sys: Mutex<SysFallback>,
    /// Pause one fallback after copying catalog paths, with no database locks held.
    #[cfg(all(test, target_os = "linux"))]
    fallback_snapshot_hook: Mutex<Option<FallbackSnapshotHook>>,
}

mod db;
mod document;
mod entries;
mod face;
mod fallback;
mod names;
mod outline;
mod scoped;
mod system;

pub use document::{is_document_font_name, is_unsupported_document_font_name};
pub use entries::{FamilyEntry, FamilySource, Technology};
#[cfg(test)]
pub(crate) use face::last_resort_face;
pub use face::{
    DOCUMENT_FONTS_FOLDER, DocumentFonts, FALLBACK_FAMILY, FaceRef, FontFace, FontSource, MAX_DOCUMENT_FONT_BYTES, MAX_DOCUMENT_FONT_FILES,
    MAX_DOCUMENT_FONTS_TOTAL, bundled,
};
#[cfg(test)]
use face::{FontBytes, make_face};
pub(crate) use face::{measured_top, plausible};
#[cfg(all(test, target_os = "linux"))]
use fallback::FallbackSnapshotHook;
#[cfg(not(target_arch = "wasm32"))]
use fallback::SysFallback;
pub use fallback::sans_by_name;
pub use names::{base_style, same_style};
use outline::FlipPen;
pub use scoped::ScopedFonts;
#[cfg(all(test, not(target_arch = "wasm32")))]
use system::font_dirs_in;
pub use system::{ReloadedFonts, file_added, system_font_dirs};

impl FlipPen {
    /// Room for one more path element. A glyph that expands past [`outline::MAX_OUTLINE_ELEMENTS`]
    /// (a variable-font composite repeating a complex base) stops growing here, and
    /// [`outline::font_outline`] then returns no outline rather than a truncated one.
    fn has_room(&self) -> bool {
        self.0.elements().len() < outline::MAX_OUTLINE_ELEMENTS
    }
}

impl OutlinePen for FlipPen {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.has_room() {
            self.0.move_to((x as f64, -y as f64));
        }
    }
    fn line_to(&mut self, x: f32, y: f32) {
        if self.has_room() {
            self.0.line_to((x as f64, -y as f64));
        }
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        if self.has_room() {
            self.0.quad_to((cx0 as f64, -cy0 as f64), (x as f64, -y as f64));
        }
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        if self.has_room() {
            self.0.curve_to((cx0 as f64, -cy0 as f64), (cx1 as f64, -cy1 as f64), (x as f64, -y as f64));
        }
    }
    fn close(&mut self) {
        if self.has_room() {
            self.0.close_path();
        }
    }
}

#[cfg(test)]
mod tests;
