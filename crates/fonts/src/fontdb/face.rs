use super::db::NEXT_ID;
use super::names::{aliases, face_names, legacy_family_differs, name, norm, style_italic, style_weight, wws_names};
use super::outline::has_serifs;
use super::{Arc, DrawSettings, FileRef, FontGroup, GlyphId, Location, LocationRef, MetadataProvider, Ordering, OutlinePen, Size, StringId};

/// The family used when a requested family is unknown (the UI sans).
pub const FALLBACK_FAMILY: &str = "Source Sans 3";

/// The bundled fonts (OFL), as font file bytes. Japanese fonts are not bundled: they come from
/// the optional craft-fonts build input ([`crate::japanese_document_fonts`]).
pub fn bundled() -> &'static [&'static [u8]] {
    BUNDLED
}

pub(super) static BUNDLED: &[&[u8]] = &[
    include_bytes!("../../../../assets/fonts/SourceSans3-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSans3-Semibold.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSans3-Bold.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSans3-It.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSerif4-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSerif4-It.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSerif4-Semibold.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSerif4-Bold.ttf"),
    include_bytes!("../../../../assets/fonts/SourceSerif4-BoldIt.ttf"),
    include_bytes!("../../../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../../../assets/fonts/JetBrainsMono-Regular.ttf"),
];

#[derive(Clone)]
pub(super) enum FontBytes {
    Static(&'static [u8]),
    Owned(Arc<Vec<u8>>),
}

/// Where a face's font came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontSource {
    /// Compiled into DesignCraft.
    Bundled,
    /// Font data handed to [`FontDb::add_font`], with no file behind it.
    Memory,
    /// An installed font file (the system's or the user's font folders, or one the platform
    /// lists outside them).
    Installed(std::path::PathBuf),
    /// A font file in a document's `Document Fonts` folder ([`FontDb::load_document_fonts`]).
    Document(std::path::PathBuf),
    /// A font of a `Document Fonts` folder handed over as its contents (a browser's folder or a
    /// zip; [`FontDb::load_document_font_files`]), named by its path in what was handed over. No
    /// file on this computer is behind it.
    DocumentContents(String),
}

/// The folder beside a document whose fonts the document brings with it (as File › Package
/// writes it).
pub const DOCUMENT_FONTS_FOLDER: &str = "Document Fonts";

/// Caps on what a `Document Fonts` folder (untrusted files) can make [`FontDb::load_document_fonts`]
/// read: font files read, bytes per file and bytes in all.
pub const MAX_DOCUMENT_FONT_FILES: usize = 200;

pub const MAX_DOCUMENT_FONT_BYTES: u64 = 256 << 20;

pub const MAX_DOCUMENT_FONTS_TOTAL: u64 = 512 << 20;

/// What [`FontDb::load_document_fonts`] did: the scope the document looks its fonts up in (0 when
/// the folder gave none), the faces in it, and a note for each file skipped.
#[derive(Debug, Default)]
pub struct DocumentFonts {
    pub scope: u32,
    pub faces: usize,
    pub skipped: Vec<String>,
}

/// One loaded font face.
pub struct FontFace {
    pub(super) id: u32,
    /// Typographic family name (e.g. "Source Sans 3").
    pub family: String,
    /// Typographic style name (e.g. "Semibold", "Italic").
    pub style: String,
    /// The WWS family and style names (name IDs 21 and 22) when they differ from the typographic
    /// ones: InDesign names an optical-size face by them ("Kepler Std Display" / "Light").
    pub wws: Option<(String, String)>,
    /// usWeightClass-style weight (400 = regular).
    pub weight: f32,
    pub italic: bool,
    /// Where the font came from (a file to copy when packaging, a document's own font).
    pub source: FontSource,
    pub(super) bytes: FontBytes,
    pub(super) index: u32,
    pub upem: f64,
    /// Ascender in font units (positive = up).
    pub ascent: f64,
    /// OS/2 typographic ascender in font units (the ascent when the font has no usable one): the
    /// Ascent first baseline offset.
    pub typo_ascent: f64,
    /// Descender in font units (positive = down).
    pub descent: f64,
    /// Cap height and x height in font units (without plausible OS/2 values, the cap height is the
    /// top of the H, and either is estimated from the ascent): the Cap Height and x Height first
    /// baseline offsets.
    pub cap_height: f64,
    pub x_height: f64,
    pub shaper: harfrust::ShaperData,
    /// Variable fonts: the named instance's axis settings (user units; empty = default instance),
    /// the normalised location and the shaper's view of it.
    pub coords: Vec<([u8; 4], f32)>,
    location: Location,
    pub instance: Option<harfrust::ShaperInstance>,
    /// Basic Multilingual Plane coverage bitset, built on first use.
    bmp: std::sync::OnceLock<Box<[u64]>>,
    /// The ideographic em box, read on first use.
    em: std::sync::OnceLock<((f64, f64), crate::vertical::EmBoxSource)>,
    /// The ideographic character face box, read on first use.
    icf: std::sync::OnceLock<(f64, f64)>,
    /// The font menu group and native family name, read on first use.
    group: std::sync::OnceLock<(FontGroup, Option<String>)>,
    pub(super) family_aliases: Vec<String>,
    pub(super) style_aliases: Vec<String>,
    /// Format, class and PANOSE numbers (the font menus), read on first use.
    kind: std::sync::OnceLock<crate::kind::FaceKind>,
    /// The PostScript name, read on first use.
    postscript: std::sync::OnceLock<Option<String>>,
}

/// A cheap `Copy` handle to a face. Faces are never unloaded, so the handle lives for the rest of
/// the process; unlike cloning an `Arc`, copying it touches no shared reference count (which made
/// parallel composition scale negatively).
#[derive(Clone, Copy)]
pub struct FaceRef(pub(crate) &'static FontFace);

impl FontFace {
    pub fn data(&self) -> &[u8] {
        match &self.bytes {
            FontBytes::Static(b) => b,
            FontBytes::Owned(v) => v.as_slice(),
        }
    }

    pub fn skrifa(&self) -> Option<skrifa::FontRef<'_>> {
        skrifa::FontRef::from_index(self.data(), self.index).ok()
    }

    /// The face's format, class and PANOSE numbers, as the font menus show and filter them.
    pub fn kind(&self) -> crate::kind::FaceKind {
        *self.kind.get_or_init(|| {
            let mut kind = self.skrifa().map(|f| crate::kind::read_kind(&f, &self.family)).unwrap_or_default();
            // Nothing in the tables or the name: look at the letters.
            if kind.class == crate::kind::FontClass::Other
                && let Some(serifs) = has_serifs(self)
            {
                kind.class = if serifs { crate::kind::FontClass::Serif } else { crate::kind::FontClass::SansSerif };
            }
            kind
        })
    }

    pub fn hb(&self) -> Option<harfrust::FontRef<'_>> {
        harfrust::FontRef::from_index(self.data(), self.index).ok()
    }

    /// Where in the design space glyphs, metrics and outlines come from.
    pub fn location(&self) -> LocationRef<'_> {
        (&self.location).into()
    }

    /// Is this a named instance of a variable font?
    pub fn is_variable(&self) -> bool {
        !self.coords.is_empty()
    }

    /// Face index within the font file (collections); 0 for plain fonts.
    pub fn index(&self) -> u32 {
        self.index
    }

    /// Unique id of this face within the process.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// System placeholder fonts draw generic boxes rather than the requested character.
    pub fn is_placeholder(&self) -> bool {
        matches!(norm(self.family.trim_start_matches('.')).as_str(), "lastresort")
    }

    /// Does the face map `c` to a real glyph?
    pub fn covers(&self, c: char) -> bool {
        if self.is_placeholder() {
            return false;
        }
        let cp = c as u32;
        if cp < 0x1_0000 {
            let bits = self.bmp.get_or_init(|| {
                let mut b = vec![0u64; 1024].into_boxed_slice();
                if let Some(f) = self.skrifa() {
                    for (cp, gid) in f.charmap().mappings() {
                        if cp < 0x1_0000 && gid.to_u32() != 0 {
                            b[(cp / 64) as usize] |= 1 << (cp % 64);
                        }
                    }
                }
                b
            });
            return bits[(cp / 64) as usize] & (1 << (cp % 64)) != 0;
        }
        self.skrifa().is_some_and(|f| f.charmap().map(c).is_some_and(|gid| gid.to_u32() != 0))
    }

    /// Units per em.
    pub fn units_per_em(&self) -> f64 {
        self.upem
    }

    /// (ascent, descent) in font units, both positive.
    pub fn vertical_metrics(&self) -> (f64, f64) {
        (self.ascent, self.descent)
    }

    /// Every mapped character and its glyph id, sorted by code point (the Glyphs panel).
    pub fn chars(&self) -> Vec<(char, u32)> {
        let Some(f) = self.skrifa() else { return vec![] };
        let mut v: Vec<(char, u32)> = f.charmap().mappings().filter_map(|(cp, g)| char::from_u32(cp).map(|c| (c, g.to_u32()))).collect();
        v.sort_unstable_by_key(|x| x.0);
        v.dedup_by_key(|x| x.0);
        v
    }

    /// Advance width of glyph `gid` in font units.
    pub fn advance(&self, gid: u32) -> f64 {
        self.skrifa()
            .and_then(|f| f.glyph_metrics(Size::unscaled(), self.location()).advance_width(GlyphId::new(gid)))
            .map(|a| a as f64)
            .unwrap_or(self.upem * 0.5)
    }

    /// Vertical advance (down the line) of glyph `gid` in font units: `vmtx`, else one em.
    pub fn v_advance(&self, gid: u32) -> f64 {
        crate::vertical::VMetrics::new(self).advance(GlyphId::new(gid))
    }

    /// Height of glyph `gid`'s vertical origin above its baseline in font units: `VORG`, else its
    /// top plus its `vmtx` top side bearing, else the em box top. Across, the origin is at half the
    /// horizontal advance. Upright glyphs in vertical text hang from it on the line's centre.
    pub fn v_origin(&self, gid: u32) -> f64 {
        crate::vertical::VMetrics::new(self).origin(GlyphId::new(gid))
    }

    /// The ideographic em box (top, bottom) in font units, y up, one em tall (Japanese fonts:
    /// typically 880, -120): `BASE` `idtp`/`ideo`; else, for a CJK font, from the OS/2 typo
    /// ascender when the typo ascender and descender span one em; else centred on half the cap
    /// height (OS/2, else the `H` glyph's top); else 0.88 em above the baseline.
    pub fn em_box(&self) -> (f64, f64) {
        self.em.get_or_init(|| crate::vertical::em_box(self)).0
    }

    /// [`Self::em_box`] when the font's tables give it, `None` for the 0.88 em fallback.
    pub fn declared_em_box(&self) -> Option<(f64, f64)> {
        let (b, source) = *self.em.get_or_init(|| crate::vertical::em_box(self));
        (source != crate::vertical::EmBoxSource::Assumed).then_some(b)
    }

    /// [`Self::em_box`] when it is the font's own ideographic em box (`BASE`, or a CJK font's
    /// one-em typo ascender and descender); `None` for a font that has none, whose em box is
    /// placed by its cap height or assumed.
    pub fn ideographic_em_box(&self) -> Option<(f64, f64)> {
        let (b, source) = *self.em.get_or_init(|| crate::vertical::em_box(self));
        (source == crate::vertical::EmBoxSource::Ideographic).then_some(b)
    }

    /// The ideographic character face (ICF) box (top, bottom) in font units, y up: `BASE`
    /// `icft`/`icfb`, else the em box inset by 5% of the em at the top and bottom.
    pub fn icf_box(&self) -> (f64, f64) {
        *self.icf.get_or_init(|| crate::vertical::icf_box(self))
    }

    /// The font menu group the font is for and, for a CJK group, its family name in that language
    /// (see [`crate::FamilyInfo`]); read from the font once.
    pub fn menu_group(&self) -> (FontGroup, Option<&str>) {
        let (g, n) = self.group.get_or_init(|| self.skrifa().map(|f| crate::group::classify(&f, &self.family)).unwrap_or_default());
        (*g, n.as_deref())
    }

    /// The PostScript name (`name` ID 6), read from the font once. None for a variable font's
    /// named instance: the file's name belongs to its default instance.
    pub fn postscript_name(&self) -> Option<&str> {
        self.postscript
            .get_or_init(|| if self.is_variable() { None } else { self.skrifa().and_then(|f| name(&f, &[StringId::POSTSCRIPT_NAME])) })
            .as_deref()
    }
    /// The PostScript name of this face as an instance of its variable font (Adobe TN #5902): a
    /// named instance's name, or one built from the axis values for a point between them. `None`
    /// for a static face; the default point gets the file's `name` ID 6.
    ///
    /// [`Self::postscript_name`] is the file's own `name` ID 6, which names the font's default
    /// instance: embedding by it put every weight of a variable font into a PDF under one name
    /// (#1690).
    pub fn instance_postscript_name(&self) -> Option<String> {
        if !self.is_variable() {
            return None;
        }
        crate::psname::instance_postscript_name(&self.skrifa()?, &self.coords)
    }

    /// A character that draws glyph `gid`: the lowest the `cmap` lists for it, leaving out control
    /// characters and the soft hyphen, which text never draws. None when no such character
    /// reaches it. A symbol font's glyph comes back as the private-use character it is listed
    /// under (Webdings U+F034, not `4`): the byte reaches the glyph only through a lookup of one
    /// character, so [`Self::covers`] doesn't count it and a fallback font would draw it.
    pub fn char_for_glyph(&self, gid: u32) -> Option<char> {
        if gid == 0 || self.is_placeholder() {
            return None;
        }
        self.skrifa()?
            .charmap()
            .mappings()
            .filter(|&(_, g)| g.to_u32() == gid)
            .filter_map(|(cp, _)| char::from_u32(cp))
            .filter(|&c| !c.is_control() && c != '\u{AD}')
            .min()
    }

    /// Glyph id for `c` (0 = .notdef).
    pub fn glyph_for(&self, c: char) -> u32 {
        self.skrifa().and_then(|f| f.charmap().map(c)).map(|g| g.to_u32()).unwrap_or(0)
    }

    /// Parsed CFF version 1 table, if this face carries one.
    fn cff1(&self) -> Option<skrifa::raw::ps::cff::CffFontRef<'_>> {
        use skrifa::raw::{ps::cff::CffFontRef, types::Tag};
        let f = self.skrifa()?;
        let data = f.table_data(Tag::new(b"CFF "))?;
        CffFontRef::new_cff(data.as_bytes(), 0, None).ok()
    }

    /// Whether this face is a CID-keyed CFF font (carries a `CFF ` table with ROS / FDArray).
    pub fn is_cid_keyed(&self) -> bool {
        self.cff1().is_some_and(|cff| cff.is_cid())
    }

    /// Character ID (CID) of glyph `gid` in a CID-keyed CFF font; `None` for non-CID fonts or
    /// unmapped glyphs.
    pub fn glyph_cid(&self, gid: u32) -> Option<u16> {
        let cff = self.cff1().filter(|c| c.is_cid())?;
        cff.charset()?.string_id(GlyphId::new(gid)).map(|s| s.to_u16())
    }

    /// CID of every glyph in a CID-keyed CFF font, indexed by GID, built in one linear pass over
    /// the charset. `None` for non-CID fonts.
    pub fn glyph_cids(&self) -> Option<Vec<Option<u16>>> {
        let cff = self.cff1().filter(|c| c.is_cid())?;
        let charset = cff.charset()?;
        Some(cff_charset_sids(&charset).into_iter().map(|s| s.map(|sid| sid.to_u16())).collect())
    }

    /// PostScript glyph name of `gid` from the `post` table or a name-keyed `CFF ` table.
    /// Returns `None` when neither table supplies a non-empty name (including CID-keyed fonts,
    /// whose CFF charset holds CIDs rather than string IDs).
    pub fn glyph_name(&self, gid: u32) -> Option<String> {
        use skrifa::raw::TableProvider;
        let f = self.skrifa()?;
        if let Ok(post) = f.post()
            && post.num_names() != 0
        {
            return u16::try_from(gid).ok().and_then(|id| post.glyph_name(skrifa::GlyphId16::new(id))).filter(|s| !s.is_empty()).map(str::to_owned);
        }
        let cff = self.cff1().filter(|c| !c.is_cid())?;
        let sid = cff.charset()?.string_id(GlyphId::new(gid))?;
        cff_glyph_name(cff.string(sid)?).map(str::to_owned)
    }

    /// Borrowed PostScript glyph-name table parsed in one linear pass over `post` or name-keyed
    /// `CFF `. Looking up any GID is O(1) and allocates nothing.
    pub fn glyph_names(&self) -> GlyphNames<'_> {
        use skrifa::raw::{TableProvider, tables::post::DEFAULT_GLYPH_NAMES, types::Version16Dot16};
        let Some(f) = self.skrifa() else { return GlyphNames(GlyphNamesInner::None) };
        if let Ok(post) = f.post()
            && post.num_names() != 0
        {
            match post.version() {
                Version16Dot16::VERSION_1_0 => return GlyphNames(GlyphNamesInner::PostV1),
                Version16Dot16::VERSION_2_0 => {
                    let indices = post.glyph_name_index().unwrap_or_default();
                    // Only decode up to the highest custom index referenced; u16 indices bound this to <= 65_278.
                    let max_custom =
                        indices.iter().filter_map(|i| usize::from(i.get()).checked_sub(DEFAULT_GLYPH_NAMES.len())).max().map_or(0, |m| m + 1);
                    let custom = if max_custom == 0 {
                        Vec::new()
                    } else {
                        post.string_data()
                            .map(|sd| sd.iter().take(max_custom).map(|r| r.ok().map(|s| s.as_str()).filter(|s| !s.is_empty())).collect())
                            .unwrap_or_default()
                    };
                    return GlyphNames(GlyphNamesInner::PostV2 { indices, custom });
                }
                _ => {}
            }
        }
        if let Some(cff) = self.cff1().filter(|c| !c.is_cid())
            && let Some(charset) = cff.charset()
        {
            return GlyphNames(GlyphNamesInner::Cff { cff, sids: cff_charset_sids(&charset) });
        }
        GlyphNames(GlyphNamesInner::None)
    }

    /// Does the font class its glyphs (GDEF glyph classes), so [`Self::glyph_is_mark`] can tell its
    /// marks? AAT fonts often have no GDEF table.
    pub fn has_glyph_classes(&self) -> bool {
        use skrifa::raw::TableProvider;
        self.skrifa().and_then(|f| f.gdef().ok()).is_some_and(|gdef| gdef.glyph_class_def().is_some_and(|c| c.is_ok()))
    }

    /// GDEF identifies marks even when shaping merges their source cluster with a base.
    pub fn glyph_is_mark(&self, gid: u32) -> bool {
        use skrifa::raw::TableProvider;
        self.skrifa()
            .and_then(|f| f.gdef().ok())
            .and_then(|gdef| gdef.glyph_class_def()?.ok())
            .is_some_and(|classes| classes.get(GlyphId::new(gid)) == 3)
    }

    /// Does the font's licence forbid passing it on? OS/2 `fsType` Restricted License embedding
    /// (bit 1) without a less restrictive bit (Preview & Print, Editable). Fonts without an OS/2
    /// table aren't restricted.
    pub fn restricted_licence(&self) -> bool {
        let fs_type = self.fs_type().unwrap_or(0);
        fs_type & 0x0002 != 0 && fs_type & 0x000C == 0
    }

    /// Does the font's licence allow embedding bitmaps only? OS/2 `fsType` bit 9: the outlines
    /// may not be passed on, so the font file can't be packaged whole.
    pub fn bitmap_only(&self) -> bool {
        self.fs_type().is_some_and(|t| t & 0x0200 != 0)
    }

    /// The font's OS/2 `fsType` (embedding licence bits), None when the font has no OS/2 table it
    /// can read: the font doesn't say, which isn't the same as 0 (installable).
    pub fn fs_type(&self) -> Option<u16> {
        use skrifa::raw::TableProvider;
        self.skrifa().and_then(|f| f.os2().ok()).map(|t| t.fs_type())
    }
}

/// Expand a CFF1 charset into a GID-indexed table in one O(num_glyphs) pass.
/// Walks Format 1/2 ranges directly so an overflowing range does not truncate later valid ranges
/// (matching `Charset::string_id` without quadratic per-GID scans).
fn cff_charset_sids(charset: &skrifa::raw::ps::cff::charset::Charset<'_>) -> Vec<Option<skrifa::raw::ps::string::Sid>> {
    use skrifa::raw::ps::{
        cff::charset::{CharsetKind, CustomCharset},
        string::Sid,
    };
    // CFF1 INDEX counts fit in u16; cap defensively against malformed tables.
    let n = charset.num_glyphs().min(65_536) as usize;
    let mut out = vec![None; n];
    if n == 0 {
        return out;
    }
    let fill_ranges = |out: &mut [Option<Sid>], ranges: &mut dyn Iterator<Item = (u32, usize)>| {
        if let Some(first_slot) = out.first_mut() {
            *first_slot = Some(Sid::new(0));
        }
        let mut gid = 1usize;
        for (first, n_left) in ranges {
            let count = out.len().saturating_sub(gid).min(n_left.saturating_add(1));
            if let Some(slice) = out.get_mut(gid..gid + count) {
                for (offset, slot) in slice.iter_mut().enumerate() {
                    *slot = first.checked_add(offset as u32).and_then(|v| u16::try_from(v).ok()).map(Sid::new);
                }
            }
            gid += count;
            if gid >= out.len() {
                break;
            }
        }
    };
    match charset.kind() {
        CharsetKind::Custom(CustomCharset::Format1(fmt)) => {
            fill_ranges(&mut out, &mut fmt.ranges().iter().map(|r| (u32::from(r.first.get()), usize::from(r.n_left))));
        }
        CharsetKind::Custom(CustomCharset::Format2(fmt)) => {
            fill_ranges(&mut out, &mut fmt.ranges().iter().map(|r| (u32::from(r.first.get()), usize::from(r.n_left.get()))));
        }
        _ => {
            for (gid, sid) in charset.iter() {
                if let Some(slot) = out.get_mut(gid.to_u32() as usize) {
                    *slot = Some(sid);
                }
            }
        }
    }
    out
}

/// Non-empty UTF-8 CFF glyph name, capped at `post` v2's 255-byte Pascal-string limit so a
/// malformed multi-megabyte CFF string cannot stall sorting or tooltips.
fn cff_glyph_name(bytes: &[u8]) -> Option<&str> {
    (1..=255).contains(&bytes.len()).then(|| std::str::from_utf8(bytes).ok()).flatten()
}

/// Borrowed PostScript glyph-name table parsed in one linear pass over `post` or name-keyed `CFF `.
pub struct GlyphNames<'a>(GlyphNamesInner<'a>);

enum GlyphNamesInner<'a> {
    None,
    PostV1,
    PostV2 { indices: &'a [skrifa::raw::types::BigEndian<u16>], custom: Vec<Option<&'a str>> },
    Cff { cff: skrifa::raw::ps::cff::CffFontRef<'a>, sids: Vec<Option<skrifa::raw::ps::string::Sid>> },
}

impl<'a> GlyphNames<'a> {
    /// PostScript glyph name of `gid`, or `None` when the font supplies no non-empty name for it.
    pub fn get(&self, gid: u32) -> Option<&'a str> {
        use skrifa::raw::tables::post::DEFAULT_GLYPH_NAMES;
        let gid = usize::from(u16::try_from(gid).ok()?);
        match &self.0 {
            GlyphNamesInner::None => None,
            GlyphNamesInner::PostV1 => DEFAULT_GLYPH_NAMES.get(gid).copied().filter(|s| !s.is_empty()),
            GlyphNamesInner::PostV2 { indices, custom } => {
                let idx = usize::from(indices.get(gid)?.get());
                if idx < DEFAULT_GLYPH_NAMES.len() {
                    DEFAULT_GLYPH_NAMES.get(idx).copied().filter(|s| !s.is_empty())
                } else {
                    custom.get(idx - DEFAULT_GLYPH_NAMES.len()).copied().flatten()
                }
            }
            GlyphNamesInner::Cff { cff, sids } => cff_glyph_name(cff.string(sids.get(gid).copied().flatten()?)?),
        }
    }
}

/// One face found in a font file: index, family, style and (variable fonts) the named instance's
/// axis settings.
pub(super) type Found = (u32, String, String, Vec<([u8; 4], f32)>);

/// Parse every face in `data` (a font file or collection); a variable font yields one face per
/// named instance (InDesign lists them as styles).
pub(super) fn enumerate_faces(data: &[u8]) -> Vec<Found> {
    /// A collection's count is input: what a damaged one can make the loop try.
    const MAX_FACES: u32 = 1024;
    let count = match FileRef::new(data) {
        Ok(FileRef::Font(_)) => 1,
        Ok(FileRef::Collection(c)) => c.len().min(MAX_FACES),
        Err(_) => 0,
    };
    /// Named instances listed from one file, all its faces together: each is a face of its own,
    /// and a collection's faces can share one table of thousands.
    const MAX_INSTANCES: usize = 4096;
    let mut out = Vec::new();
    let mut instances = 0usize;
    // Records looked at, kept or not: duplicate or unnamed ones cost a name lookup too.
    let mut inspected = 0usize;
    for i in 0..count {
        let Ok(f) = skrifa::FontRef::from_index(data, i) else { continue };
        let Some((family, style)) = face_names(&f) else { continue };
        let axes = f.axes();
        let mut named = Vec::new();
        // The styles taken, ASCII-lowercased: a lookup, not a search of those before.
        let mut taken = std::collections::HashSet::new();
        for ni in f.named_instances().iter() {
            if instances >= MAX_INSTANCES || inspected >= MAX_INSTANCES {
                break;
            }
            inspected += 1;
            let Some(style) = name(&f, &[ni.subfamily_name_id()]) else { continue };
            if !taken.insert(style.to_ascii_lowercase()) {
                continue;
            }
            instances += 1;
            let coords: Vec<([u8; 4], f32)> = axes.iter().zip(ni.user_coords()).map(|(a, v)| (a.tag().to_be_bytes(), v)).collect();
            named.push((i, style, coords));
        }
        if named.is_empty() {
            out.push((i, family, style, Vec::new()));
        } else {
            out.extend(named.into_iter().map(|(i, s, c)| (i, family.clone(), s, c)));
        }
    }
    out
}

/// The compiled-in Source Sans 3 Regular, for a database that somehow has no faces at all.
pub(crate) fn last_resort_face() -> Arc<FontFace> {
    static FACE: std::sync::OnceLock<Arc<FontFace>> = std::sync::OnceLock::new();
    FACE.get_or_init(|| {
        // The font is compiled in (`include_bytes!`), so parsing it can't depend on input; the
        // `last_resort_face_parses` test proves it on every run.
        #[allow(clippy::expect_used)]
        let face = make_face(FontBytes::Static(BUNDLED[0]), FontSource::Bundled, 0, FALLBACK_FAMILY.into(), "Regular".into(), Vec::new())
            .expect("the compiled-in Source Sans 3 Regular parses");
        Arc::new(face)
    })
    .clone()
}

pub(super) fn make_face(
    bytes: FontBytes,
    source: FontSource,
    index: u32,
    family: String,
    style: String,
    coords: Vec<([u8; 4], f32)>,
) -> Option<FontFace> {
    let data: &[u8] = match &bytes {
        FontBytes::Static(b) => b,
        FontBytes::Owned(v) => v.as_slice(),
    };
    let f = skrifa::FontRef::from_index(data, index).ok()?;
    let settings: Vec<(skrifa::Tag, f32)> = coords.iter().map(|(t, v)| (skrifa::Tag::new(t), *v)).collect();
    let location = if coords.is_empty() { Location::default() } else { f.axes().location(settings.iter().copied()) };
    let m = f.metrics(Size::unscaled(), &location);
    let upem = m.units_per_em.max(1) as f64;
    let a = f.attributes();
    let wws = wws_names(&f, &family, &style);
    let hb = harfrust::FontRef::from_index(data, index).ok()?;
    let shaper = harfrust::ShaperData::new(&hb);
    let instance = (!coords.is_empty())
        .then(|| harfrust::ShaperInstance::from_variations(&hb, settings.iter().map(|(t, v)| harfrust::Variation { tag: *t, value: *v })));
    let axis = |tag: &[u8; 4]| coords.iter().find(|(t, _)| t == tag).map(|(_, v)| *v);
    let weight = axis(b"wght").unwrap_or(if coords.is_empty() { a.weight.value() } else { style_weight(&style) });
    let italic = axis(b"ital")
        .map(|v| v >= 0.5)
        .or(axis(b"slnt").map(|v| v.abs() > 0.1))
        .unwrap_or(!matches!(a.style, skrifa::attribute::Style::Normal) || style_italic(&style));
    let family_aliases = aliases(&f, &[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]);
    // A legacy subfamily (name ID 2) names the face within its RIBBI family (ID 1). When that
    // family isn't the typographic one ("Legacy Sans Black" in "Legacy Sans"), its "Regular" is
    // no style of this family: a document asking for a Regular the family lacks must see it missing.
    let ribbi_family_differs = legacy_family_differs(&f);
    let has_typographic_subfamily = name(&f, &[StringId::TYPOGRAPHIC_SUBFAMILY_NAME]).is_some();
    let style_ids: &[StringId] = if ribbi_family_differs && has_typographic_subfamily {
        &[StringId::TYPOGRAPHIC_SUBFAMILY_NAME]
    } else {
        &[StringId::TYPOGRAPHIC_SUBFAMILY_NAME, StringId::SUBFAMILY_NAME]
    };
    let style_aliases = aliases(&f, style_ids);
    Some(FontFace {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        family,
        style,
        wws,
        weight,
        italic,
        upem,
        ascent: m.ascent as f64,
        typo_ascent: typo_ascent(&f, &location, upem).unwrap_or(m.ascent as f64),
        descent: -(m.descent as f64),
        // Fonts with an OS/2 table older than version 2 don't declare these: measure them from
        // flat-topped letters before falling back to a share of the ascent, which can be far off
        // (drop caps are sized from the cap height).
        cap_height: plausible(m.cap_height.map(f64::from), upem)
            .or_else(|| measured_top(&f, (&location).into(), &['H', 'I', 'E', 'T'], upem))
            .unwrap_or(m.ascent as f64 * 0.72),
        x_height: plausible(m.x_height.map(f64::from), upem)
            .or_else(|| measured_top(&f, (&location).into(), &['x', 'z', 'v'], upem))
            .unwrap_or(m.ascent as f64 * 0.5),
        shaper,
        coords,
        location,
        instance,
        source,
        bytes,
        index,
        bmp: std::sync::OnceLock::new(),
        em: std::sync::OnceLock::new(),
        family_aliases,
        style_aliases,
        icf: std::sync::OnceLock::new(),
        group: std::sync::OnceLock::new(),
        kind: std::sync::OnceLock::new(),
        postscript: std::sync::OnceLock::new(),
    })
}

/// A font's height above the baseline (font units) if it is plausible: above 0 and at most 4 em.
pub(crate) fn plausible(v: Option<f64>, upem: f64) -> Option<f64> {
    v.filter(|v| *v > 0.0 && *v <= 4.0 * upem)
}

/// The top of the first of `chars` the font has a non-empty outline for, in font units: the
/// highest point of its unhinted outline at `location`, if [`plausible`]. For flat-topped letters
/// that is the cap height (`H`) or x-height (`x`).
pub(crate) fn measured_top(f: &skrifa::FontRef<'_>, location: LocationRef<'_>, chars: &[char], upem: f64) -> Option<f64> {
    struct Top(f32);
    impl OutlinePen for Top {
        fn move_to(&mut self, _x: f32, y: f32) {
            self.0 = self.0.max(y);
        }
        fn line_to(&mut self, _x: f32, y: f32) {
            self.0 = self.0.max(y);
        }
        fn quad_to(&mut self, _cx: f32, _cy: f32, _x: f32, y: f32) {
            self.0 = self.0.max(y);
        }
        fn curve_to(&mut self, _cx0: f32, _cy0: f32, _cx1: f32, _cy1: f32, _x: f32, y: f32) {
            self.0 = self.0.max(y);
        }
        fn close(&mut self) {}
    }
    let cmap = f.charmap();
    let glyphs = f.outline_glyphs();
    chars.iter().find_map(|&c| {
        let g = glyphs.get(cmap.map(c)?)?;
        let mut pen = Top(f32::NEG_INFINITY);
        g.draw(DrawSettings::unhinted(Size::unscaled(), location), &mut pen).ok()?;
        plausible(Some(f64::from(pen.0)), upem)
    })
}

/// The OS/2 typographic ascender in font units at `location`, if the font has an OS/2 table and
/// the value is [`plausible`].
fn typo_ascent(f: &skrifa::FontRef<'_>, location: &Location, upem: f64) -> Option<f64> {
    use skrifa::raw::TableProvider;
    let mut v = f.os2().ok()?.s_typo_ascender() as f64;
    if !location.coords().is_empty()
        && let Ok(mvar) = f.mvar()
    {
        v += mvar.metric_delta(skrifa::raw::tables::mvar::tags::HASC, location.coords()).map_or(0.0, |d| d.to_f64());
    }
    plausible(Some(v), upem)
}

#[cfg(test)]
mod tests_heights {
    use super::*;
    use crate::testing::{font_mapping, with_table_u16};

    fn face_of(bytes: Vec<u8>) -> FontFace {
        make_face(FontBytes::Owned(Arc::new(bytes)), FontSource::Memory, 0, "Test".into(), "Regular".into(), Vec::new()).unwrap()
    }

    /// `font` with OS/2 sxHeight and sCapHeight set to 0 (undeclared).
    fn undeclared(font: Vec<u8>) -> Vec<u8> {
        with_table_u16(with_table_u16(font, b"OS/2", 86, 0).unwrap(), b"OS/2", 88, 0).unwrap()
    }

    /// The top of Source Sans 3's glyph for `c` from its bounding box (font units).
    fn bbox_top(c: char) -> f64 {
        let f = skrifa::FontRef::new(BUNDLED[0]).unwrap();
        f.glyph_metrics(Size::unscaled(), LocationRef::default()).bounds(f.charmap().map(c).unwrap()).unwrap().y_max as f64
    }

    /// A font that doesn't declare its cap height and x-height gets them measured from its
    /// flat-topped letters, also when it lacks the first choices `H` and `x`; a font that
    /// declares them keeps them.
    #[test]
    fn undeclared_heights_are_measured_from_outlines() {
        let glyphs = [('H', 'H'), ('x', 'x'), ('E', 'E'), ('z', 'z')];
        for (glyphs, cap, x) in [(&glyphs[..], 'H', 'x'), (&glyphs[2..], 'E', 'z')] {
            let face = face_of(undeclared(font_mapping("Heights", glyphs).unwrap()));
            let (cap, x) = (bbox_top(cap), bbox_top(x));
            assert!(cap > x && x > 0.0);
            assert!((face.cap_height - cap).abs() <= 1.0, "{glyphs:?}: cap height {} vs {cap}", face.cap_height);
            assert!((face.x_height - x).abs() <= 1.0, "{glyphs:?}: x-height {} vs {x}", face.x_height);
        }
        let declared = face_of(font_mapping("Heights", &glyphs).unwrap());
        assert_eq!((declared.cap_height, declared.x_height), (660.0, 486.0), "Source Sans 3 Regular's OS/2 values");
        // Declared values win over the outlines: `H` drawn as `x` doesn't lower the cap height.
        let face = face_of(font_mapping("Heights", &[('H', 'x'), ('x', 'H')]).unwrap());
        assert_eq!((face.cap_height, face.x_height), (declared.cap_height, declared.x_height));
    }

    /// Without any of the letters, or with only empty outlines, the heights fall back to a share
    /// of the ascent.
    #[test]
    fn heights_without_measurable_letters_fall_back_to_the_ascent() {
        for glyphs in [&[('a', 'a')][..], &[('H', ' '), ('x', ' ')]] {
            let face = face_of(undeclared(font_mapping("Heights", glyphs).unwrap()));
            assert_eq!((face.cap_height, face.x_height), (face.ascent * 0.72, face.ascent * 0.5), "{glyphs:?}");
        }
    }
}

#[cfg(test)]
mod tests_glyph_metadata {
    use super::*;
    use crate::testing::{font_mapping, with_cid_cff, with_name_cff, with_post_v2, with_post_v3};

    fn face_of(bytes: Vec<u8>) -> FontFace {
        make_face(FontBytes::Owned(Arc::new(bytes)), FontSource::Memory, 0, "Test".into(), "Regular".into(), Vec::new()).unwrap()
    }

    #[test]
    fn truetype_post_v2_and_v3_report_names_without_cids() {
        let base = font_mapping("MetaTTF", &[('A', 'A'), ('é', 'é')]).unwrap();
        let v2 = face_of(base.clone());
        let g_a = v2.glyph_for('A');
        let g_e = v2.glyph_for('é');
        assert!(!v2.is_cid_keyed());
        assert_eq!(v2.glyph_cid(g_a), None);
        assert_eq!(v2.glyph_cids(), None);
        assert_eq!(v2.glyph_name(g_a).as_deref(), Some("A"));
        assert!(v2.glyph_name(g_e).is_some(), "Source Sans 3 post v2 names accented glyphs");
        let names = v2.glyph_names();
        assert_eq!(names.get(g_a), v2.glyph_name(g_a).as_deref());
        assert_eq!(names.get(g_e), v2.glyph_name(g_e).as_deref());

        let v3 = face_of(with_post_v3(&base).unwrap());
        assert!(!v3.is_cid_keyed());
        assert_eq!(v3.glyph_name(g_a), None);
        let v3_names = v3.glyph_names();
        assert_eq!((v3_names.get(g_a), v3_names.get(g_e)), (None, None));
    }

    #[test]
    fn post_v2_one_pass_matches_glyph_name_across_valid_empty_and_malformed_entries() {
        // Real bundled Source Sans 3 has hundreds of custom post v2 names beyond index 257.
        let bundled = face_of(BUNDLED[0].to_vec());
        let bundled_names = bundled.glyph_names();
        for (_, gid) in bundled.chars() {
            assert_eq!(bundled_names.get(gid), bundled.glyph_name(gid).as_deref(), "mismatch at GID {gid}");
        }

        // Synthetic post v2 mixing standard (< 258), valid custom, malformed non-ASCII, empty,
        // and valid custom strings after the malformed one (plus an out-of-range index).
        let base = font_mapping("MixedPost", &[('A', 'A')]).unwrap();
        let indices = [
            0,   // ".notdef" (standard)
            36,  // "A" (standard)
            258, // custom[0]: "first.custom"
            259, // custom[1]: non-ASCII -> None
            260, // custom[2]: empty -> None
            261, // custom[3]: "after.bad" (must still resolve after malformed entry)
            262, // out of bounds -> None
            258, // duplicate index sharing custom[0]
        ];
        let custom: &[&[u8]] = &[b"first.custom", b"\xffbad", b"", b"after.bad"];
        let face = face_of(with_post_v2(&base, &indices, custom).unwrap());
        let names = face.glyph_names();
        for gid in 0..indices.len() as u32 {
            assert_eq!(names.get(gid), face.glyph_name(gid).as_deref(), "post v2 mismatch at GID {gid}");
        }
        assert_eq!(names.get(2), Some("first.custom"));
        assert_eq!(names.get(3), None);
        assert_eq!(names.get(4), None);
        assert_eq!(names.get(5), Some("after.bad"));
        assert_eq!(names.get(6), None);
        assert_eq!(names.get(7), Some("first.custom"));
    }

    #[test]
    fn cid_keyed_cff_reports_cids_and_never_mistakes_cids_for_glyph_names() {
        let base = font_mapping("MetaCID", &[('A', 'A'), ('B', 'B'), ('C', 'C')]).unwrap();
        let probe = face_of(base.clone());
        let (ga, gb, gc) = (probe.glyph_for('A') as u16, probe.glyph_for('B') as u16, probe.glyph_for('C') as u16);
        // Include a small CID (< 391, which overlaps CFF standard SIDs) to prove it is never
        // misinterpreted as a PostScript glyph name.
        let bytes = with_cid_cff(&base, &[(ga, 900), (gb, 34), (gc, 500)]).unwrap();
        let face = face_of(bytes);
        assert!(face.is_cid_keyed());
        assert_eq!(face.glyph_cid(u32::from(ga)), Some(900));
        assert_eq!(face.glyph_cid(u32::from(gb)), Some(34));
        assert_eq!(face.glyph_cid(u32::from(gc)), Some(500));
        let map = face.glyph_cids().expect("CID map present");
        assert_eq!(map[usize::from(ga)], Some(900));
        assert_eq!(map[usize::from(gb)], Some(34));
        assert_eq!(map[usize::from(gc)], Some(500));
        assert_eq!(face.glyph_name(u32::from(gb)), None, "CID 34 must not be decoded as standard SID");
        let names = face.glyph_names();
        assert_eq!((names.get(u32::from(ga)), names.get(u32::from(gb)), names.get(u32::from(gc))), (None, None, None));
    }

    #[test]
    fn name_keyed_cff_reports_glyph_names_without_cids() {
        let base = font_mapping("MetaCFF", &[('A', 'A'), ('B', 'B'), ('C', 'C')]).unwrap();
        let probe = face_of(base.clone());
        let (ga, gb, gc) = (probe.glyph_for('A') as u16, probe.glyph_for('B') as u16, probe.glyph_for('C') as u16);
        let huge = "x".repeat(300);
        let bytes = with_name_cff(&base, &[(ga, "zeta.custom"), (gb, "alpha.custom"), (gc, &huge)]).unwrap();
        let face = face_of(bytes);
        assert!(!face.is_cid_keyed());
        assert_eq!(face.glyph_cid(u32::from(ga)), None);
        assert_eq!(face.glyph_cids(), None);
        assert_eq!(face.glyph_name(u32::from(ga)).as_deref(), Some("zeta.custom"));
        assert_eq!(face.glyph_name(u32::from(gb)).as_deref(), Some("alpha.custom"));
        assert_eq!(face.glyph_name(u32::from(gc)), None, "oversized CFF glyph name is ignored");
        let names = face.glyph_names();
        assert_eq!(names.get(u32::from(ga)), Some("zeta.custom"));
        assert_eq!(names.get(u32::from(gb)), Some("alpha.custom"));
        assert_eq!(names.get(u32::from(gc)), None);
    }

    #[test]
    fn cff_range_charset_overflow_preserves_subsequent_ranges() {
        use crate::testing::{with_cid_cff_raw_charset, with_name_cff_raw_charset};

        let base = font_mapping("RangeOverflow", &[('A', 'A')]).unwrap();
        // Format 1 ranges (first: u16 BE, nLeft: u8) and Format 2 ranges (first: u16 BE, nLeft: u16 BE):
        // (1, 1) -> GID 1=1, GID 2=2; (65535, 1) -> GID 3=65535, GID 4=overflow(None); (10, 1) -> GID 5=10.
        let mut fmt1 = vec![1u8];
        for (first, n_left) in [(1u16, 1u8), (65_535, 1), (10, 1)] {
            fmt1.extend_from_slice(&first.to_be_bytes());
            fmt1.push(n_left);
        }
        let mut fmt2 = vec![2u8];
        for (first, n_left) in [(1u16, 1u16), (65_535, 1), (10, 1)] {
            fmt2.extend_from_slice(&first.to_be_bytes());
            fmt2.extend_from_slice(&n_left.to_be_bytes());
        }

        for charset in [&fmt1[..], &fmt2[..]] {
            let named = face_of(with_name_cff_raw_charset(&base, 6, &[], charset).unwrap());
            let names = named.glyph_names();
            for gid in 0..6u32 {
                assert_eq!(names.get(gid), named.glyph_name(gid).as_deref(), "name mismatch at GID {gid}");
            }
            assert_eq!(names.get(4), None, "overflowing SID in range must yield None");
            assert!(names.get(5).is_some(), "valid range after overflow must still resolve");

            let cid_face = face_of(with_cid_cff_raw_charset(&base, 6, charset).unwrap());
            let cids = cid_face.glyph_cids().expect("CID table present");
            for gid in 0..6u32 {
                assert_eq!(cids[gid as usize], cid_face.glyph_cid(gid), "CID mismatch at GID {gid}");
            }
            assert_eq!(cids[4], None);
            assert_eq!(cids[5], Some(10));
        }
    }
}
