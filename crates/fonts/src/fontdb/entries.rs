//! The families a document's fonts give, in Font menu order, with what the menus and automation
//! say about each ([`FamilyEntry`]): its format, where its faces come from, whether it is one of
//! two fonts of one name in two technologies, and when it was added.

use std::collections::{HashMap, HashSet};

use craft_font_catalog::is_private_family;
#[cfg(not(target_arch = "wasm32"))]
use craft_font_catalog::{FaceInfo, Outlines, Source};
use skrifa::raw::types::Tag;

use super::face::{FontFace, FontSource};
use super::names::norm;
use super::{FamilyInfo, FontGroup, ScopedFonts};
use crate::kind::FontFormat;

/// The outlines a face draws with. Two fonts of one family name in different technologies list as
/// two families, `"<family> (TT)"` and `"<family> (OTF)"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Technology {
    /// TrueType outlines (`glyf`).
    TrueType,
    /// PostScript outlines (`CFF `, `CFF2`, or composite `VARC` glyphs).
    Cff,
}

impl Technology {
    /// The suffix the Font menu adds to a duplicate family for it: `TT` or `OTF`.
    pub fn suffix(self) -> &'static str {
        match self {
            Technology::TrueType => "TT",
            Technology::Cff => "OTF",
        }
    }

    /// The technology of a loaded face, judged as the catalog judges an installed one: the first of
    /// its outline tables in the order `glyf`, `CFF `, `CFF2`, `VARC`.
    pub(super) fn of_face(f: &FontFace) -> Technology {
        let Some(font) = f.skrifa() else { return Technology::TrueType };
        let has = |tag: &[u8; 4]| font.table_data(Tag::new(tag)).is_some();
        if !has(b"glyf") && [b"CFF ", b"CFF2", b"VARC"].into_iter().any(has) { Technology::Cff } else { Technology::TrueType }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn of_info(c: &FaceInfo) -> Technology {
        match c.outlines {
            Outlines::TrueType => Technology::TrueType,
            _ => Technology::Cff,
        }
    }
}

/// Where a family's faces come from, as the Font menu's sets and `font.families` filter by them.
/// A face counts under every source it belongs to: a font store face is installed, store and added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FamilySource {
    /// Installed: the system's, the font store's or the app fonts folder's.
    Installed,
    /// The suite's font store.
    Store,
    /// The app fonts folder.
    App,
    /// Bundled with DesignCraft.
    Bundled,
    /// Added to the installed fonts: the font store's and the app folder's, and fonts added while the app runs.
    Added,
    /// The document's own fonts.
    Document,
}

impl FamilySource {
    pub const ALL: [FamilySource; 6] =
        [FamilySource::Installed, FamilySource::Store, FamilySource::App, FamilySource::Bundled, FamilySource::Added, FamilySource::Document];

    /// Its name in automation (`installed`, `store`, `app`, `bundled`, `added`, `document`).
    pub fn name(self) -> &'static str {
        match self {
            FamilySource::Installed => "installed",
            FamilySource::Store => "store",
            FamilySource::App => "app",
            FamilySource::Bundled => "bundled",
            FamilySource::Added => "added",
            FamilySource::Document => "document",
        }
    }

    /// The source named `name` ([`FamilySource::name`]).
    pub fn from_name(name: &str) -> Option<FamilySource> {
        FamilySource::ALL.into_iter().find(|s| s.name() == name)
    }

    fn of_font_source(source: &FontSource) -> &'static [FamilySource] {
        match source {
            FontSource::Bundled => &[FamilySource::Bundled],
            FontSource::Memory => &[FamilySource::Added],
            FontSource::Installed(_) => &[FamilySource::Installed],
            FontSource::App(_) => &[FamilySource::Installed, FamilySource::App, FamilySource::Added],
            FontSource::Document(_) | FontSource::DocumentContents(_) => &[FamilySource::Document],
        }
    }

    /// The sources of a catalog face from `source`; `in_app_folder`: its file is in DesignCraft's fonts folder. The other
    /// folders DesignCraft adds to the catalog (Office's fonts, a Flatpak host's font store) hold installed fonts.
    #[cfg(not(target_arch = "wasm32"))]
    fn of_catalog(source: Source, in_app_folder: bool) -> &'static [FamilySource] {
        match source {
            Source::System => &[FamilySource::Installed],
            Source::Store => &[FamilySource::Installed, FamilySource::Store, FamilySource::Added],
            Source::App if in_app_folder => &[FamilySource::Installed, FamilySource::App, FamilySource::Added],
            Source::App => &[FamilySource::Installed],
            Source::Bundled => &[FamilySource::Bundled],
            Source::User => &[FamilySource::Added],
            Source::Document => &[FamilySource::Document],
        }
    }
}

/// A family as the Font menu lists it, with what automation (`font.families`) reports about it.
#[derive(Clone, Debug, PartialEq)]
pub struct FamilyEntry {
    /// The name a pick stores as the text's family: the family, with its technology's suffix
    /// (`"F (OTF)"`) for a duplicate.
    pub family: String,
    /// The name the menu shows ([`FamilyInfo::label`]), with the suffix for a duplicate.
    pub label: String,
    pub group: FontGroup,
    /// How many styles it has.
    pub styles: usize,
    /// The format of its Regular face, else of its first (upright and lightest first).
    pub format: FontFormat,
    /// Where its faces come from, in [`FamilySource::ALL`] order.
    pub sources: Vec<FamilySource>,
    /// For a family installed in two technologies as two fonts (different PostScript names), the
    /// technology of this entry; the other is another entry.
    pub duplicate: Option<Technology>,
    /// When its newest font file was added (created, else last modified), in seconds since the
    /// Unix epoch; `None` when no face has a file.
    pub added: Option<u64>,
    /// Only the document's own fonts have it.
    pub document_only: bool,
    /// The family without a suffix and its native name, which the menu's search matches.
    info: FamilyInfo,
}

impl FamilyEntry {
    /// Does the Font menu's search for `query` find it? Either of its names matches, ignoring case.
    pub fn matches(&self, query: &str) -> bool {
        self.info.matches(&query.trim().to_lowercase())
    }

    /// Has it a face from `source`?
    pub fn has_source(&self, source: FamilySource) -> bool {
        self.sources.contains(&source)
    }
}

/// One face of a family, loaded or installed, as an entry needs it.
struct Face<'a> {
    style: String,
    italic: bool,
    weight: f32,
    technology: Technology,
    postscript: Option<&'a str>,
    format: Format<'a>,
    sources: &'static [FamilySource],
    file: Option<&'a std::path::Path>,
    own: bool,
}

/// A face's format, read when the entry needs it.
enum Format<'a> {
    Loaded(&'a FontFace),
    /// An installed face's, from the catalog (the web has none).
    #[cfg(not(target_arch = "wasm32"))]
    Known(FontFormat),
}

impl Format<'_> {
    fn get(&self) -> FontFormat {
        match self {
            Format::Loaded(f) => f.kind().format,
            #[cfg(not(target_arch = "wasm32"))]
            Format::Known(format) => *format,
        }
    }
}

/// The faces of one family, and its group and native name from the first of them.
struct Family<'a> {
    name: String,
    group: FontGroup,
    native: Option<String>,
    faces: Vec<Face<'a>>,
}

impl<'a> Face<'a> {
    /// A loaded face, from `sources`.
    fn loaded(f: &'a FontFace, own: bool, sources: &'static [FamilySource]) -> Face<'a> {
        Face {
            style: norm(&f.style),
            italic: f.italic,
            weight: f.weight,
            technology: Technology::of_face(f),
            postscript: f.postscript_name(),
            format: Format::Loaded(f),
            sources,
            file: f.source.path(),
            own,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn installed(c: &'a FaceInfo, sources: &'static [FamilySource]) -> Face<'a> {
        let format = if c.color {
            FontFormat::Color
        } else if c.variable {
            FontFormat::Variable
        } else if c.outlines == Outlines::TrueType {
            FontFormat::TrueType
        } else {
            FontFormat::OpenType
        };
        Face {
            style: norm(&c.style),
            italic: c.italic,
            weight: c.weight,
            technology: Technology::of_info(c),
            postscript: c.postscript_name.as_deref(),
            format: Format::Known(format),
            sources,
            file: c.path.as_deref(),
            own: false,
        }
    }

    /// Are `self` and `other` one font? Only a PostScript name both have and share says so, as
    /// the font picker splits a family into a row per technology.
    fn same_font(&self, other: &Face<'_>) -> bool {
        matches!((self.postscript, other.postscript), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
    }
}

/// When the file at `path` was added (created, else last modified), in seconds since the Unix epoch.
fn file_added(path: &std::path::Path) -> Option<u64> {
    Some(super::system::file_added(path)?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

impl ScopedFonts<'_> {
    /// The families this document sees (its own fonts, then the shared ones), in Font menu order
    /// ([`crate::sort_for_menu`], `english` as there), each as [`FamilyEntry`] describes it. The
    /// document's own faces stand in for the shared faces of the same family and style. A family
    /// whose faces are two fonts in two technologies is two entries, one per technology. Private
    /// system families and the faces the platform leaves out of its list are not listed, as in the
    /// Font menu.
    pub fn family_entries(&self, english: bool) -> Vec<FamilyEntry> {
        let shared = self.db.read_faces();
        #[cfg(not(target_arch = "wasm32"))]
        let installed = self.db.read_catalog();
        // A face read from an installed file keeps the sources the catalog gives that file (a font
        // store face stays the store's once loaded).
        #[cfg(not(target_arch = "wasm32"))]
        let in_app_folder = self.db.in_app_fonts_dir();
        #[cfg(not(target_arch = "wasm32"))]
        let file_sources: HashMap<&std::path::Path, &'static [FamilySource]> = installed
            .iter()
            .filter_map(|c| Some((c.path.as_deref()?, FamilySource::of_catalog(c.source, c.path.as_deref().is_some_and(&in_app_folder)))))
            .collect();
        let sources_of = |f: &FontFace| -> &'static [FamilySource] {
            #[cfg(not(target_arch = "wasm32"))]
            if let FontSource::Installed(p) | FontSource::App(p) = &f.source
                && let Some(sources) = file_sources.get(p.as_path())
            {
                return sources;
            }
            FamilySource::of_font_source(&f.source)
        };
        let mut families: Vec<Family<'_>> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut family_of = |name: &str, group: &dyn Fn() -> (FontGroup, Option<String>)| -> usize {
            *at.entry(name.to_lowercase()).or_insert_with(|| {
                let (group, native) = group();
                families.push(Family { name: name.to_string(), group, native, faces: Vec::new() });
                families.len() - 1
            })
        };
        let mut indexes: Vec<(usize, Face<'_>)> = Vec::new();
        // The document's own styles, which the shared faces of that family and style give way to.
        let own_styles: HashSet<(String, String)> = self.own().iter().map(|f| (f.family.to_lowercase(), norm(&f.style))).collect();
        let superseded = |family: &str, style: &str| own_styles.contains(&(family.to_lowercase(), norm(style)));
        for (f, own) in self.own().iter().map(|f| (f, true)).chain(shared.iter().map(|f| (f, false))) {
            if f.style.contains('{') || (!own && (superseded(&f.family, &f.style) || is_private_family(&f.family))) {
                continue;
            }
            let i = family_of(&f.family, &|| {
                let (group, native) = f.menu_group();
                (group, native.map(str::to_string))
            });
            indexes.push((i, Face::loaded(f, own, sources_of(f))));
        }
        #[cfg(not(target_arch = "wasm32"))]
        for c in installed.iter() {
            // A face read from its file is among the loaded faces already.
            let loaded = shared.iter().any(|f| {
                f.family.eq_ignore_ascii_case(&c.family)
                    && norm(&f.style) == norm(&c.style)
                    && matches!((f.postscript_name(), c.postscript_name.as_deref()), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
            });
            if loaded || superseded(&c.family, &c.style) || is_private_family(&c.family) || c.is_hidden() {
                continue;
            }
            let i = family_of(&c.family, &|| self.db.catalog_group(c));
            let sources = FamilySource::of_catalog(c.source, c.path.as_deref().is_some_and(&in_app_folder));
            indexes.push((i, Face::installed(c, sources)));
        }
        for (i, face) in indexes {
            families[i].faces.push(face);
        }
        let mut out: Vec<FamilyEntry> = families.into_iter().flat_map(|family| family.entries(english)).collect();
        out.sort_by_cached_key(|e| (e.group, e.label.to_lowercase()));
        out
    }

    /// The format of `family` (a name with a format suffix: of that technology's faces), as
    /// [`FamilyEntry::format`] gives it; `None` when the family isn't available.
    pub fn family_format(&self, family: &str) -> Option<FontFormat> {
        if !self.has_family(family) {
            return None;
        }
        let style = if self.has_style(family, "Regular") { "Regular".to_string() } else { self.styles(family).into_iter().next()? };
        Some(self.face(family, &style).kind().format)
    }
}

impl Family<'_> {
    /// The family's entry, or one per technology when its faces are two fonts in two technologies.
    fn entries(self, english: bool) -> Vec<FamilyEntry> {
        let (tt, cff): (Vec<&Face<'_>>, Vec<&Face<'_>>) = self.faces.iter().partition(|f| f.technology == Technology::TrueType);
        let split = tt.iter().any(|a| cff.iter().any(|b| !a.same_font(b)));
        if split {
            vec![self.entry(&tt, Some(Technology::TrueType), english), self.entry(&cff, Some(Technology::Cff), english)]
        } else {
            vec![self.entry(&self.faces.iter().collect::<Vec<_>>(), None, english)]
        }
    }

    fn entry(&self, faces: &[&Face<'_>], duplicate: Option<Technology>, english: bool) -> FamilyEntry {
        let info = FamilyInfo { family: self.name.clone(), group: self.group, native: self.native.clone() };
        let suffixed = |name: &str| duplicate.map_or_else(|| name.to_string(), |t| format!("{name} ({})", t.suffix()));
        let regular = faces
            .iter()
            .find(|f| f.style == "regular")
            .or_else(|| faces.iter().min_by(|a, b| a.italic.cmp(&b.italic).then(a.weight.total_cmp(&b.weight)).then(a.style.cmp(&b.style))));
        let styles: HashSet<&str> = faces.iter().map(|f| f.style.as_str()).collect();
        let present: HashSet<FamilySource> = faces.iter().flat_map(|f| f.sources.iter().copied()).collect();
        let mut files: Vec<&std::path::Path> = faces.iter().filter_map(|f| f.file).collect();
        files.sort();
        files.dedup();
        FamilyEntry {
            family: suffixed(&self.name),
            label: suffixed(info.label(english)),
            group: self.group,
            styles: styles.len(),
            format: regular.map_or(FontFormat::TrueType, |f| f.format.get()),
            sources: FamilySource::ALL.into_iter().filter(|s| present.contains(s)).collect(),
            duplicate,
            added: files.into_iter().filter_map(file_added).max(),
            document_only: faces.iter().all(|f| f.own),
            info,
        }
    }
}
