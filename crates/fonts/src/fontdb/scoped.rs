use super::entries::Technology;
#[cfg(test)]
use super::face::{BUNDLED, FontSource, enumerate_faces};
use super::face::{FALLBACK_FAMILY, FontFace, last_resort_face, make_face};
use super::fallback::{cjk_chain, script_chain};
use super::names::{
    alternate_names, base_style, has_wws_family, indesign_optical_size, known_as, norm, style_italic, style_weight, suffix_technology, wws_of,
};
#[cfg(not(target_arch = "wasm32"))]
use super::names::{catalog_aliases, catalog_wws};
use super::{Arc, BezPath, FamilyInfo, FontDb, MetadataProvider, PoisonError};

/// One document's view of the [`FontDb`] ([`FontDb::scoped`]): the fonts of its `Document Fonts`
/// folder, then the shared fonts (bundled, installed, added). Other documents' fonts aren't in it.
#[derive(Clone)]
pub struct ScopedFonts<'a> {
    pub(super) db: &'a FontDb,
    /// The document's font scope (0 without fonts of its own).
    pub(super) scope: u32,
    /// The document's own faces, in the folder's file order (none without a scope).
    pub(super) own: Option<Arc<[Arc<FontFace>]>>,
}

impl ScopedFonts<'_> {
    pub(super) fn own(&self) -> &[Arc<FontFace>] {
        self.own.as_deref().unwrap_or(&[])
    }

    /// The catalog as this document sees it, its own fonts first, for a font picker. `None` for a
    /// document without fonts of its own (scope 0) or a closed scope: the whole catalog applies.
    pub fn catalog_view(&self) -> Option<craft_font_catalog::CatalogView> {
        if self.scope == 0 {
            return None;
        }
        let listed = *self.db.catalog_scopes.read().unwrap_or_else(PoisonError::into_inner).get(&self.scope)?;
        Some(self.db.catalog.view(listed))
    }

    /// Resolve localized and legacy family names without confusing replacement fonts with
    /// installed originals. Document-local names take precedence over shared fonts.
    ///
    /// In each scope (the document's faces, loaded faces, the catalog) an exact typographic name
    /// wins, then a WWS family name (an optical-size face's, see `find`), which names its faces as
    /// it is, then the aliases. An optical-size face's legacy family name (name ID 1) is usually
    /// its WWS name, so the aliases must not claim it first.
    pub fn canonical_family(&self, family: &str) -> Option<String> {
        let is = |name: &str| name.eq_ignore_ascii_case(family);
        let in_faces = |faces: &[Arc<FontFace>]| -> Option<String> {
            if let Some(f) = faces.iter().find(|f| is(&f.family)) {
                return Some(f.family.clone());
            }
            if let Some(w) = faces.iter().find_map(|f| f.wws.as_ref().filter(|w| is(&w.0))) {
                return Some(w.0.clone());
            }
            faces.iter().find(|f| f.family_aliases.iter().any(|alias| is(alias))).map(|f| f.family.clone())
        };
        if let Some(name) = in_faces(self.own()).or_else(|| in_faces(&self.db.read_faces())) {
            return Some(name);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let catalog = self.db.read_catalog();
            if let Some(c) = catalog.iter().find(|c| is(&c.family)) {
                return Some(c.family.clone());
            }
            if let Some(w) = catalog.iter().find_map(|c| c.wws_family.as_ref().filter(|w| is(w))) {
                return Some(w.clone());
            }
            if let Some(c) = catalog.iter().find(|c| catalog_aliases(c).any(is)) {
                return Some(c.family.clone());
            }
        }
        None
    }

    /// Whether the requested style exists, including localized names and axis instances.
    pub fn has_style(&self, family: &str, style: &str) -> bool {
        if !self.has_family(family) {
            return false;
        }
        let face = self.face(family, style);
        Self::is_named_style(&face, family, style)
            || (face.coords.is_empty() && Self::names_family(&face, family) && face.style_aliases.iter().any(|alias| norm(alias) == norm(style)))
    }

    /// Is `face` one `family` names? `face` takes a face's legacy family name
    /// (`Source Serif 4 Semibold`, name ID 1) to its typographic family and looks the style up
    /// there, so `Source Serif 4 Semibold` `Regular` finds Source Serif 4 Regular: another
    /// face, which Find Font and preflight called exact (#2618).
    fn names_family(face: &FontFace, family: &str) -> bool {
        let names = |f: &str| f.eq_ignore_ascii_case(&face.family) || face.family_aliases.iter().any(|alias| alias.eq_ignore_ascii_case(f));
        std::iter::once(family).chain(alternate_names(family)).any(names)
    }

    /// Is `face`, found for `family`, named `style` by its own style name or, for an optical-size
    /// face, its WWS names? Not by an alias: a Light face's legacy subfamily is often "Regular".
    fn is_named_style(face: &FontFace, family: &str, style: &str) -> bool {
        // A style with axis settings (`Regular {wght:650}`) matches by its base name only on a
        // face those settings apply to (an instance); a static face draws without them.
        // InDesign's optical size style (`Optical Size-37.860 Light`) is that named style with an
        // `opsz` setting (`Light {opsz:37.86}`).
        let spec = indesign_optical_size(style);
        let spec = spec.as_deref().unwrap_or(style);
        let axes_apply = !spec.contains('{') || !face.coords.is_empty();
        let wws_named = |w: &(String, String)| {
            std::iter::once(family).chain(alternate_names(family)).any(|f| w.0.eq_ignore_ascii_case(f))
                && norm(&w.1) == norm(base_style(spec))
                && axes_apply
        };
        if !Self::names_family(face, family) {
            return face.wws.as_ref().is_some_and(wws_named);
        }
        norm(&face.style) == norm(style)
            // An optical-size face asked for by its WWS names.
            || face.wws.as_ref().is_some_and(wws_named)
    }

    /// Prefer known metric-compatible substitutes, then an appropriate script family. This
    /// never changes `has_family`: a usable substitute is still a missing original font.
    pub fn substitute_family(&self, family: &str) -> String {
        let lower = family.to_lowercase();
        let candidates: &[&str] = match lower.as_str() {
            "calibri" | "calibri light" => &["Carlito", "Liberation Sans"],
            "cambria" | "cambria math" => &["Caladea", "Liberation Serif"],
            "arial" | "helvetica" => &["Liberation Sans", "Arial", "Helvetica"],
            "times new roman" | "times" => &["Liberation Serif", "Times New Roman", "Times"],
            "courier new" | "courier" => &["Liberation Mono", "Courier New", "Courier"],
            _ if lower.contains("arabic") || lower.contains("naskh") => &["Amiri", "Noto Naskh Arabic", "Geeza Pro"],
            // Adobe's Japanese and Latin faces (not installed without a Creative Cloud licence) fall
            // back to their open-source counterparts: Source Han / Noto CJK are Adobe-Google's,
            // Source Serif / Sans are Adobe's own answers to Minion and Myriad. 明朝 (Japanese
            // serif) is matched here, before the Chinese 宋 arm below, which therefore no longer
            // needs it.
            _ if family.contains("明朝") || (lower.starts_with("koz") && lower.contains("min")) || lower.starts_with("ryumin") => {
                &["Source Han Serif JP", "Noto Serif JP", "Noto Serif CJK JP", "Yu Mincho", "BIZ UDMincho", "MS Mincho"]
            }
            _ if family.contains("ゴシック") || lower.starts_with("koz") || lower.starts_with("gothicbbb") => {
                &["Source Han Sans JP", "Noto Sans JP", "Noto Sans CJK JP", "Yu Gothic", "BIZ UDPGothic", "MS Gothic"]
            }
            _ if lower.starts_with("minion") => &["Source Serif 4", "Source Serif Pro", "Liberation Serif"],
            _ if lower.starts_with("myriad") => &["Source Sans 3", "Source Sans Pro", "Liberation Sans"],
            _ if family.contains('楷') => &["Kaiti SC", "STKaiti", "KaiTi", "Songti SC"],
            _ if family.contains("仿宋") => &["STFangsong", "FangSong", "Songti SC"],
            _ if family.contains('宋') => &["Songti SC", "Noto Serif CJK SC", "SimSun"],
            _ if family.contains('黑') || family.contains("雅黑") => &["PingFang SC", "Noto Sans CJK SC", "Microsoft YaHei"],
            _ if family.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) => &["Songti SC", "Noto Serif CJK SC", "PingFang SC"],
            _ => &[],
        };
        candidates.iter().find_map(|name| self.canonical_family(name)).unwrap_or_else(|| FALLBACK_FAMILY.to_string())
    }

    /// A replacement suggestion must cover the text being replaced, not just its main script.
    /// Ties retain the preferred substitute; this does not install or redefine any font.
    pub fn replacement_face(&self, family: &str, style: &str, characters: &[char]) -> Arc<FontFace> {
        let mut best = self.face(family, style);
        let coverage = |face: &FontFace| characters.iter().filter(|&&c| c.is_whitespace() || c.is_control() || face.covers(c)).count();
        let mut score = coverage(&best);
        let candidates: &[&str] = if characters.iter().any(|c| ('\u{0600}'..='\u{08ff}').contains(c)) {
            &["Amiri", "Noto Naskh Arabic", "Al Bayan", "Damascus", "Geeza Pro", "Arial"]
        } else if characters.iter().any(|c| ('\u{3400}'..='\u{9fff}').contains(c)) {
            &["Songti SC", "Kaiti SC", "Noto Serif CJK SC", "PingFang SC", "Noto Sans CJK SC"]
        } else {
            &["Source Serif 4", "Source Sans 3", "Inter"]
        };
        for candidate in candidates {
            if score == characters.len() {
                break;
            }
            if !self.has_family(candidate) {
                continue;
            }
            let face = self.face(candidate, style);
            let next = coverage(&face);
            if next > score {
                best = face;
                score = next;
            }
        }
        best
    }

    /// Family names available (the document's, loaded and cataloged system fonts), sorted and
    /// deduplicated.
    pub fn families(&self) -> Vec<String> {
        let mut v: Vec<String> = self.own().iter().chain(self.db.read_faces().iter()).map(|f| f.family.clone()).collect();
        #[cfg(not(target_arch = "wasm32"))]
        v.extend(self.db.read_catalog().iter().map(|c| c.family.clone()));
        v.sort_by_key(|a| a.to_lowercase());
        v.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        v
    }

    /// The available families as the font menus list them (see [`ScopedFonts::families`]), each
    /// with its group and native name, unsorted ([`crate::sort_for_menu`] orders them).
    pub fn family_infos(&self) -> Vec<FamilyInfo> {
        let mut out: Vec<FamilyInfo> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for f in self.own().iter().chain(self.db.read_faces().iter()) {
            if seen.insert(f.family.to_lowercase()) {
                let (group, native) = f.menu_group();
                out.push(FamilyInfo { family: f.family.clone(), group, native: native.map(str::to_string) });
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        for c in self.db.read_catalog().iter() {
            if seen.insert(c.family.to_lowercase()) {
                let (group, native) = self.db.catalog_group(c);
                out.push(FamilyInfo { family: c.family.clone(), group, native });
            }
        }
        out
    }

    /// Style names available for `family` (Regular first, then by weight).
    pub fn styles(&self, family: &str) -> Vec<String> {
        self.style_traits(family).into_iter().map(|t| t.2).collect()
    }

    /// Weight and italic of a style of `family`: from the font when it is known, else from the
    /// style's name.
    pub fn traits_of(&self, family: &str, style: &str) -> (f32, bool) {
        let base = base_style(style);
        self.style_traits(family)
            .into_iter()
            .find(|t| t.2.eq_ignore_ascii_case(base))
            .map_or((style_weight(base), style_italic(base)), |(italic, weight, _)| (weight, italic))
    }

    /// Style linking: the style of `family` that sets bold (`bold`) and italic (`italic`) as asked
    /// and keeps the other from `current` (Bold from Italic is Bold Italic). `None` when the
    /// family has no such style.
    pub fn linked_style(&self, family: &str, current: &str, bold: Option<bool>, italic: Option<bool>) -> Option<String> {
        let (weight, cur_italic) = self.traits_of(family, current);
        let want_italic = italic.unwrap_or(cur_italic);
        let want_weight = match bold {
            Some(true) => 700.0,
            Some(false) => 400.0,
            None => weight,
        };
        // Width words (Condensed, Extended…) of the current style are kept when the family allows.
        const WIDTHS: &[&str] = &["condensed", "compressed", "narrow", "extended", "expanded", "wide"];
        let widths = |s: &str| {
            let n = norm(s);
            WIDTHS.iter().filter(|w| n.contains(*w)).count()
        };
        let cur_widths = widths(current);
        self.style_traits(family)
            .into_iter()
            .filter(|(i, w, _)| *i == want_italic && bold.is_none_or(|b| b == (*w >= 600.0)))
            .min_by(|a, b| {
                let key = |t: &(bool, f32, String)| ((t.1 - want_weight).abs(), usize::from(widths(&t.2) != cur_widths), t.2.len());
                let (ka, kb) = (key(a), key(b));
                ka.0.total_cmp(&kb.0).then(ka.1.cmp(&kb.1)).then(ka.2.cmp(&kb.2))
            })
            .map(|t| t.2)
    }

    /// `(italic, weight, name)` of each style of `family` (the document's, loaded, or installed),
    /// Regular first, then by weight. A format suffix (`F (OTF)`) keeps the styles of its
    /// technology when the family has any (see [`Self::face`]).
    fn style_traits(&self, family: &str) -> Vec<(bool, f32, String)> {
        let v = self.exact_style_traits(family, None);
        if !v.is_empty() {
            return v;
        }
        let technology = suffix_technology(family);
        alternate_names(family)
            .map(|f| {
                let v = technology.map(|t| self.exact_style_traits(f, Some(t))).unwrap_or_default();
                if v.is_empty() { self.exact_style_traits(f, None) } else { v }
            })
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    }

    fn exact_style_traits(&self, family: &str, technology: Option<Technology>) -> Vec<(bool, f32, String)> {
        let canonical = self.canonical_family(family);
        let family = canonical.as_deref().unwrap_or(family);
        let v = self.named_style_traits(family, false, technology);
        // No face of that typographic family: the family may be a WWS name (see `find`).
        if v.is_empty() { self.named_style_traits(family, true, technology) } else { v }
    }

    /// [`ScopedFonts::exact_style_traits`] by the faces' typographic names, or by their WWS names
    /// when `by_wws`, of the faces in `technology` when it is given.
    fn named_style_traits(&self, family: &str, by_wws: bool, technology: Option<Technology>) -> Vec<(bool, f32, String)> {
        let mut v: Vec<(bool, f32, String)> = self
            .own()
            .iter()
            .chain(self.db.read_faces().iter())
            .filter(|f| !f.style.contains('{'))
            .filter_map(|f| known_as(&f.family, &f.style, wws_of(f), by_wws).map(|n| (f, n)))
            .filter(|(f, (fam, _))| fam.eq_ignore_ascii_case(family) && technology.is_none_or(|t| Technology::of_face(f) == t))
            .map(|(f, (_, style))| (f.italic, f.weight, style.to_string()))
            .collect();
        // A variable font that isn't loaded is listed under its default style: its named instances join the styles
        // once it loads, which a style menu does when it opens.
        #[cfg(not(target_arch = "wasm32"))]
        for c in self.db.read_catalog().iter().filter(|c| c.variations.is_empty()) {
            if let Some((fam, style)) = known_as(&c.family, &c.style, catalog_wws(c), by_wws)
                && fam.eq_ignore_ascii_case(family)
                && technology.is_none_or(|t| Technology::of_info(c) == t)
                && !v.iter().any(|(_, _, s)| s.eq_ignore_ascii_case(style))
            {
                v.push((style_italic(style), style_weight(style), style.to_string()));
            }
        }
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        v.dedup_by(|a, b| a.2 == b.2);
        v
    }

    /// Resolve a family + style to a face, falling back to the closest style of the family, then to
    /// Source Sans 3 Regular. Installed system fonts are found by name whatever ran before. A
    /// family that isn't found as written is looked up without surrounding spaces, then without
    /// InDesign's `$ID/` prefix or a format suffix (`Minion Pro (OTF)` → `Minion Pro`). A suffix
    /// picks the family's faces of its technology when the family has both (`(TT)` its TrueType
    /// font, `(OTF)` its CFF one), else the faces it has.
    pub fn face(&self, family: &str, style: &str) -> Arc<FontFace> {
        let canonical = self
            .canonical_family(family)
            .or_else(|| alternate_names(family).find_map(|f| self.canonical_family(f)))
            .unwrap_or_else(|| self.substitute_family(alternate_names(family).last().unwrap_or(family)));
        if let Some(f) = self.find_or_load_as(&canonical, style, self.wanted_technology(family)) {
            return f;
        }
        self.find(FALLBACK_FAMILY, style)
            .or_else(|| self.find(FALLBACK_FAMILY, "Regular"))
            .or_else(|| self.db.read_faces().first().cloned())
            .unwrap_or_else(last_resort_face)
    }

    /// The face of `family` in exactly `style` (named as [`Self::has_style`] accepts it), or None
    /// when the family or that style isn't available or its file can't be read. Unlike
    /// [`Self::face`] it never stands in another style or family: what depends on one font file,
    /// such as a glyph id, must not be read in another.
    pub fn exact_face(&self, family: &str, style: &str) -> Option<Arc<FontFace>> {
        let canonical = self.canonical_family(family).or_else(|| alternate_names(family).find_map(|f| self.canonical_family(f)))?;
        let face = self.find_or_load_as(&canonical, style, self.wanted_technology(family))?;
        let exact = norm(&face.style) == norm(style)
            || (face.coords.is_empty() && face.style_aliases.iter().any(|alias| norm(alias) == norm(style)))
            || face.wws.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(&canonical) && norm(&w.1) == norm(style));
        exact.then_some(face)
    }

    /// The technology the format suffix of `family` asks for (see [`Self::face`]); `None` when it
    /// has none, or a family is named so as written.
    fn wanted_technology(&self, family: &str) -> Option<Technology> {
        suffix_technology(family).filter(|_| self.canonical_family(family).is_none())
    }

    /// [`Self::find_or_load`], of the faces of `technology` when the family has any: that
    /// technology's face of `style`, else its closest style unless the other technology has
    /// `style` itself. A variable font's instance is made from that technology's font.
    fn find_or_load_as(&self, family: &str, style: &str, technology: Option<Technology>) -> Option<Arc<FontFace>> {
        let f = self.find_or_load(family, style)?;
        let Some(t) = technology.filter(|t| Technology::of_face(&f) != *t) else { return Some(f) };
        if style.contains('{') {
            let base = self.find_or_load_as(family, base_style(style), Some(t))?;
            return Some(if Technology::of_face(&base) == t { Self::instance_of(self.db, base, style, style).unwrap_or(f) } else { f });
        }
        // The family's fonts in that technology may not be loaded yet: another copy (a bundled
        // one) was found first.
        #[cfg(not(target_arch = "wasm32"))]
        self.db.load_cataloged_technology(family, t);
        match self.find_named(family, style, &|c| Technology::of_face(c) == t) {
            Some(g) if Self::is_style(&g, family, style) || !Self::is_style(&f, family, style) => Some(g),
            _ => Some(f),
        }
    }

    fn find_or_load(&self, family: &str, style: &str) -> Option<Arc<FontFace>> {
        if let Some(f) = self.find(family, style) {
            // Only another style of the family is loaded. Of the document's fonts alone, without a
            // face named that style (the closest style, or a Light face whose legacy subfamily is
            // "Regular"): the installed family, not loaded yet, may have one (#2619). Of a family
            // loaded already: the asked style may have been installed since (#2617).
            #[cfg(not(target_arch = "wasm32"))]
            if !style.contains('{') {
                if !Self::is_named_style(&f, family, style) && !self.db.is_loaded(family) && self.db.load_cataloged(family) {
                    return self.find(family, style);
                }
                if !Self::is_style(&f, family, style) && self.db.load_cataloged_style(family, style) {
                    return self.find(family, style);
                }
            }
            return Some(f);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.db.load_cataloged(family) {
            return self.find(family, style);
        }
        None
    }

    /// Is `face`, found for `family`, the `style` asked for (by its own, a localized or its WWS
    /// style name), not the closest of another style?
    fn is_style(face: &FontFace, family: &str, style: &str) -> bool {
        let ns = norm(style);
        norm(&face.style) == ns
            || (face.coords.is_empty() && face.style_aliases.iter().any(|alias| norm(alias) == ns))
            || face.wws.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(family) && norm(&w.1) == ns)
    }

    /// The family and style of the face whose PostScript name is `name`, ignoring case (the
    /// document's, loaded, or installed on the system, not loading it). SVGs exported from
    /// Illustrator name fonts this way (`font-family="'MyriadPro-Regular'"`).
    pub fn postscript_face(&self, name: &str) -> Option<(String, String)> {
        let named = |ps: Option<&str>| ps.is_some_and(|ps| ps.eq_ignore_ascii_case(name));
        if let Some(f) = self.own().iter().chain(self.db.read_faces().iter()).find(|f| named(f.postscript_name())) {
            return Some((f.family.clone(), f.style.clone()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(c) = self.db.read_catalog().iter().find(|c| named(c.postscript_name.as_deref())) {
            return Some((c.family.clone(), c.style.clone()));
        }
        None
    }

    /// Is `family` available (the document's, loaded, or installed on the system), as named or
    /// under an alternate name (see [`ScopedFonts::face`])?
    pub fn has_family(&self, family: &str) -> bool {
        self.canonical_family(family).is_some() || alternate_names(family).any(|f| self.canonical_family(f).is_some())
    }

    /// A variable font's axes: (tag, name, min, default, max), empty for static fonts.
    pub fn axes(&self, family: &str, style: &str) -> Vec<(String, String, f32, f32, f32)> {
        let face = self.face(family, base_style(style));
        let Some(f) = face.skrifa() else { return vec![] };
        f.axes()
            .iter()
            .map(|a| {
                let tag = String::from_utf8_lossy(&a.tag().to_be_bytes()).to_string();
                let name = f.localized_strings(a.name_id()).english_or_first().map(|s| s.to_string()).unwrap_or_else(|| tag.clone());
                (tag, name, a.min_value(), a.default_value(), a.max_value())
            })
            .collect()
    }

    /// Glyph outline in font units, y-down (flipped), cached per (face, glyph); see
    /// [`FontDb::outline`].
    pub fn outline(&self, face: &FontFace, gid: u32) -> Arc<BezPath> {
        self.db.outline(face, gid)
    }

    /// See [`FontDb::missing_box`].
    pub fn missing_box(&self, face: &FontFace) -> Option<BezPath> {
        self.db.missing_box(face)
    }

    /// `Style {wght:650,wdth:90}`: the named style's font at those axis values, made on first use.
    fn instance(&self, family: &str, style: &str) -> Option<Arc<FontFace>> {
        self.instance_named(family, style, style)
    }

    /// InDesign's optical size style (`spec` as [`indesign_optical_size`] gives it) when the font
    /// can show it: it has an `opsz` axis and the named style it starts from is the one asked for,
    /// or that style qualified by an optical size (`Text ExtraBold` for `ExtraBold`) with the same
    /// weight and slant. Otherwise `None`, so the face is found, and reported, as a substitute.
    fn optical_size_instance(&self, family: &str, spec: &str, label: &str) -> Option<Arc<FontFace>> {
        let wanted = base_style(spec);
        if indesign_optical_size(wanted).is_some() {
            return None;
        }
        let base = self.find(family, wanted)?;
        let has_opsz = base.skrifa().is_some_and(|f| f.axes().iter().any(|a| a.tag().to_be_bytes() == *b"opsz"));
        // A family named by its WWS name finds its faces by their WWS style (`Light`, not the
        // typographic `Light Display`), so that is the style to compare.
        let by_wws = !base.family.eq_ignore_ascii_case(family) && has_wws_family(&base, family);
        let base_name = base.wws.as_ref().filter(|_| by_wws).map_or(&base.style, |w| &w.1);
        // The named style itself, or one qualified by its optical size (`Text ExtraBold`), never a
        // fallback to another weight, slant or width.
        let (b, w) = (norm(base_name), norm(wanted));
        if w.is_empty() {
            return None;
        }
        // What the face adds in front of the style asked for must be an optical size (`Text`,
        // `Display`), not a width (`Cn`, `Condensed`) or anything else.
        const OPTICAL_SIZES: [&str; 12] =
            ["text", "display", "caption", "subheading", "subhead", "headline", "deck", "poster", "small", "micro", "title", "body"];
        let is_optical_size = |mut q: &str| {
            while !q.is_empty() {
                let Some(rest) = OPTICAL_SIZES.iter().find_map(|x| q.strip_prefix(x)) else { return false };
                q = rest;
            }
            true
        };
        let qualified = b.strip_suffix(w.as_str()).is_some_and(|q| !q.is_empty() && is_optical_size(q))
            && style_weight(base_name) == style_weight(wanted)
            && style_italic(base_name) == style_italic(wanted);
        if !has_opsz || !(b == w || qualified) {
            return None;
        }
        Self::instance_of(self.db, base, spec, label)
    }

    /// [`Self::instance`] for the axis settings in `spec`, the face named `label`.
    fn instance_named(&self, family: &str, spec: &str, label: &str) -> Option<Arc<FontFace>> {
        let base = self.find_or_load(family, base_style(spec))?;
        Self::instance_of(self.db, base, spec, label)
    }

    /// `base` at the axis settings in `spec`, the face named `label`.
    fn instance_of(db: &FontDb, base: Arc<FontFace>, spec: &str, label: &str) -> Option<Arc<FontFace>> {
        let style = spec;
        let open = style.find('{')?;
        if base.skrifa().is_none_or(|f| f.axes().is_empty()) {
            return Some(base);
        }
        let key = (base.id, label.to_string());
        if let Some(f) = db.instances.read().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Some(f.clone());
        }
        let mut coords = base.coords.clone();
        // The font's own axes, and where each tag is in `coords`: a setting for an axis the font
        // doesn't have changes nothing, so it isn't kept (a style string is document input).
        let axes: std::collections::HashSet<[u8; 4]> =
            base.skrifa().map(|f| f.axes().iter().map(|a| a.tag().to_be_bytes()).collect()).unwrap_or_default();
        let mut at: std::collections::HashMap<[u8; 4], usize> = std::collections::HashMap::new();
        for (i, (t, _)) in coords.iter().enumerate() {
            at.entry(*t).or_insert(i);
        }
        for kv in style[open + 1..].trim_end_matches('}').split(',') {
            let (k, v) = kv.split_once(':')?;
            let k = k.trim().as_bytes();
            let v: f32 = v.trim().parse().ok()?;
            if k.len() != 4 {
                return None;
            }
            let tag = [k[0], k[1], k[2], k[3]];
            match at.get(&tag).and_then(|i| coords.get_mut(*i)) {
                Some(c) => c.1 = v,
                None if axes.contains(&tag) => {
                    at.insert(tag, coords.len());
                    coords.push((tag, v));
                }
                None => {}
            }
        }
        let f = make_face(base.bytes.clone(), base.source.clone(), base.index, base.family.clone(), label.to_string(), coords)?;
        Some(db.instances.write().unwrap_or_else(PoisonError::into_inner).entry(key).or_insert_with(|| Arc::new(f)).clone())
    }

    pub(super) fn find(&self, family: &str, style: &str) -> Option<Arc<FontFace>> {
        if style.contains('{') {
            return self.instance(family, style);
        }
        if let Some(spec) = indesign_optical_size(style)
            && let Some(f) = self.optical_size_instance(family, &spec, style)
        {
            return Some(f);
        }
        self.find_named(family, style, &|_| true)
    }

    /// The face of `family` named `style`, else its closest style, among the faces `keep` accepts.
    fn find_named(&self, family: &str, style: &str, keep: &dyn Fn(&FontFace) -> bool) -> Option<Arc<FontFace>> {
        let faces = self.db.read_faces();
        let keep = |f: &&Arc<FontFace>| keep(f);
        // The document's fonts first: they stand in for other fonts of the same name and style,
        // and add to the other styles of their family (#2619).
        let named = |f: &&Arc<FontFace>| f.family.eq_ignore_ascii_case(family);
        let own: Vec<&Arc<FontFace>> = self.own().iter().filter(named).collect();
        // An installed face of a style the document has is replaced by it, so it isn't a candidate either.
        let kept = |f: &&Arc<FontFace>| !own.iter().any(|o| norm(&o.style) == norm(&f.style));
        let mut cands: Vec<&Arc<FontFace>> = own.iter().copied().filter(keep).chain(faces.iter().filter(named).filter(kept).filter(keep)).collect();
        // No face of that typographic family: the family may be a WWS name, whose faces carry
        // their WWS style names.
        let by_wws = cands.is_empty();
        if by_wws {
            let aliased = |f: &&Arc<FontFace>| has_wws_family(f, family);
            let own: Vec<&Arc<FontFace>> = self.own().iter().filter(aliased).collect();
            // These faces are told apart by their WWS style names (see `style_of`), not their typographic ones.
            let wws_style = |f: &FontFace| norm(f.wws.as_ref().map_or(&f.style, |w| &w.1));
            let kept = |f: &&Arc<FontFace>| !own.iter().any(|o| wws_style(o) == wws_style(f));
            cands = own.iter().copied().filter(keep).chain(faces.iter().filter(aliased).filter(kept).filter(keep)).collect();
        }
        if cands.is_empty() {
            return None;
        }
        let style_of = |f: &FontFace| -> String { norm(f.wws.as_ref().filter(|_| by_wws).map_or(&f.style, |w| &w.1)) };
        let ns = norm(style);
        // A face's own style name first: another face's legacy subfamily ("Black" faces named
        // "Regular" in their RIBBI family) or localized name must not shadow it.
        if let Some(f) = cands
            .iter()
            .find(|f| style_of(f) == ns)
            .or_else(|| cands.iter().find(|f| f.coords.is_empty() && f.style_aliases.iter().any(|alias| norm(alias) == ns)))
        {
            return Some((*f).clone());
        }
        let (tw, ti) = (style_weight(style), style_italic(style));
        cands
            .iter()
            .min_by(|a, b| {
                let sa = (a.weight - tw).abs() + if a.italic != ti { 1000.0 } else { 0.0 };
                let sb = (b.weight - tw).abs() + if b.italic != ti { 1000.0 } else { 0.0 };
                sa.total_cmp(&sb)
            })
            .map(|f| (*f).clone())
    }

    /// A face other than `exclude` that covers `c` in `language` (a BCP 47 tag, `None` when
    /// unknown). CJK characters try their language's chain first (see [`cjk_chain`]), Malayalam
    /// the fonts made for it (see [`script_chain`]); then the first face (fallback family first,
    /// then load order, the document's fonts last) that covers `c`. On native, system fonts are
    /// cataloged and loaded lazily the first time no loaded face covers a character.
    pub fn fallback_for(&self, c: char, exclude: u32, language: Option<&str>) -> Option<Arc<FontFace>> {
        self.fallback_for_styled(c, exclude, language, None)
    }

    /// [`Self::fallback_for`] following the style of the font that was asked for: `Some(true)`
    /// takes the sans chain, so a missing Dotum or Gothic face is replaced by a sans one instead
    /// of by the first installed serif (#1692). `None` keeps the chain as it was.
    pub fn fallback_for_styled(&self, c: char, exclude: u32, language: Option<&str>, prefer_sans: Option<bool>) -> Option<Arc<FontFace>> {
        if let Some(chain) = cjk_chain(c, language, prefer_sans).or_else(|| script_chain(c))
            && let Some(f) = chain.iter().find_map(|family| self.chain_face(family, c, exclude))
        {
            return Some(f);
        }
        if let Some(f) = self.loaded_fallback(c, exclude) {
            return Some(f);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.db.system_fallback(c) {
            return self.loaded_fallback(c, exclude);
        }
        None
    }

    /// The face of `family` (the document's first, regular first) that covers `c`, loading the
    /// installed family the first time a chain asks for it (native, while the system fallback is
    /// on).
    fn chain_face(&self, family: &'static str, c: char, exclude: u32) -> Option<Arc<FontFace>> {
        #[cfg(not(target_arch = "wasm32"))]
        if !self.db.is_loaded(family) {
            // Held while loading, so a parallel lookup waits for the font instead of passing it by.
            let mut sys = self.db.sys.lock().unwrap_or_else(PoisonError::into_inner);
            if sys.enabled && sys.chain_tried.insert(family) {
                self.db.load_cataloged(family);
            }
        }
        let faces = self.db.read_faces();
        let mut order: Vec<&Arc<FontFace>> =
            self.own().iter().chain(faces.iter()).filter(|f| f.id != exclude && f.family.eq_ignore_ascii_case(family)).collect();
        order.sort_by_key(|f| (f.italic, (f.weight - 400.0).abs() as i32));
        order.into_iter().find(|f| f.covers(c)).cloned()
    }

    fn loaded_fallback(&self, c: char, exclude: u32) -> Option<Arc<FontFace>> {
        let faces = self.db.read_faces();
        let mut order: Vec<&Arc<FontFace>> = faces.iter().chain(self.own().iter()).filter(|f| f.id != exclude).collect();
        order.sort_by_key(|f| (!f.family.eq_ignore_ascii_case(FALLBACK_FAMILY), f.italic, (f.weight - 400.0).abs() as i32));
        order.into_iter().find(|f| f.covers(c)).cloned()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod native_gui_document_fonts_tests {
    use super::*;

    /// The production font scope contains the canonical bundled and Japanese faces in their existing order, including bundled Hebrew/Devanagari faces, without system or injected fonts.
    #[test]
    fn native_gui_canonical_document_faces_load_without_system_or_added_fonts() {
        if crate::CRAFT_FONTS.is_empty() {
            assert!(std::env::var_os("CRAFT_FONTS_REQUIRED").is_none(), "required canonical fonts were not embedded");
            return; // Optional-input builds retain their supported Latin-only database.
        }
        let db = FontDb::with_font_dirs(Vec::new());
        db.set_system_fallback(false);
        let scope = db.scoped(0);
        let japanese = crate::japanese_document_fonts();
        assert_existing_document_faces_keep_order(&db, &japanese);
        assert_primary_bundled_faces(&db);
        assert_japanese_fonts_keep_priority(&japanese);
        let latin = db.face(crate::DEFAULT_FAMILY, "Regular");
        assert_japanese_fallback_priority(&db, latin.id());
        let admitted = assert_canonical_script_fonts(&db, &scope, latin.id());
        let loaded = loaded_faces(&db);
        let previous_len = canonical_bundled_faces(&japanese).len();
        assert_eq!(&loaded[previous_len..], admitted.as_slice(), "only the two deliberate Regular tuples follow the existing document faces");
        assert!(!scope.has_family("Unavailable Native GUI Family"));
        assert_eq!(scope.face("Unavailable Native GUI Family", "Regular").family, FALLBACK_FAMILY);
    }

    fn canonical_bundled_faces(japanese: &[&crate::CraftFont]) -> Vec<(String, String)> {
        BUNDLED
            .iter()
            .copied()
            .chain(japanese.iter().map(|font| font.bytes))
            .flat_map(enumerate_faces)
            .map(|(_, family, style, _)| (family, style))
            .collect()
    }

    fn loaded_faces(db: &FontDb) -> Vec<(String, String)> {
        db.read_faces().iter().map(|face| (face.family.clone(), face.style.clone())).collect()
    }

    fn assert_existing_document_faces_keep_order(db: &FontDb, japanese: &[&crate::CraftFont]) {
        let expected = canonical_bundled_faces(japanese);
        let loaded = loaded_faces(db);
        assert!(loaded.len() >= expected.len(), "existing bundled/Japanese faces disappeared");
        assert_eq!(&loaded[..expected.len()], expected.as_slice(), "preserve all Latin and Japanese face ordering");
    }

    fn assert_primary_bundled_faces(db: &FontDb) {
        for family in ["Source Sans 3", "Source Serif 4", "Inter", "JetBrains Mono"] {
            let face = db.face(family, "Regular");
            assert_eq!((face.family.as_str(), face.style.as_str(), &face.source), (family, "Regular", &FontSource::Bundled));
        }
    }

    fn assert_japanese_fonts_keep_priority(japanese: &[&crate::CraftFont]) {
        assert!(!japanese.is_empty(), "the required central manifest includes the existing Japanese faces");
        assert!(japanese[0].family.contains("Mincho"));
        assert_eq!(crate::japanese_ui_fonts(false)[0].family, "BIZ UDPGothic");
        assert_eq!(crate::japanese_ui_fonts(true)[0].style, "Bold");
    }

    fn assert_japanese_fallback_priority(db: &FontDb, latin_face_id: u32) {
        for language in [Some("ja"), None] {
            assert!(
                db.fallback_for('語', latin_face_id, language).is_some_and(|face| face.family.contains("Mincho")),
                "Japanese fallback changed: {language:?}"
            );
        }
    }

    fn assert_canonical_script_fonts(db: &FontDb, scope: &ScopedFonts<'_>, latin_face_id: u32) -> Vec<(String, String)> {
        let mut admitted = Vec::new();
        for (family, text) in [("Noto Sans Hebrew", "שלום עולם"), ("Noto Sans Devanagari", "नमस्ते दुनिया")] {
            let embedded: Vec<_> = crate::CRAFT_FONTS.iter().filter(|font| font.family == family && font.style == "Regular").collect();
            assert_eq!(embedded.len(), 1, "exactly one canonical {family} Regular input");
            assert_script_face_registered(db, scope, family, embedded[0].bytes);
            let face = scope.face(family, "Regular");
            assert_script_glyphs_have_document_fallback(db, latin_face_id, family, text, &face, embedded[0].bytes);
            admitted.push((family.to_string(), "Regular".to_string()));
        }
        admitted
    }

    fn assert_script_face_registered(db: &FontDb, scope: &ScopedFonts<'_>, family: &str, expected_bytes: &[u8]) {
        assert!(scope.has_family(family), "production database did not register {family}");
        assert!(scope.has_style(family, "Regular"), "{family} Regular");
        assert!(!scope.has_style(family, "Unavailable Native GUI Style"));
        assert!(db.families().iter().any(|name| name == family), "family catalog omits {family}");
        assert!(scope.family_infos().iter().any(|info| info.family == family), "menu catalog omits {family}");
        let face = scope.face(family, "Regular");
        assert_eq!((face.family.as_str(), face.style.as_str(), &face.source), (family, "Regular", &FontSource::Bundled));
        assert_eq!(face.data(), expected_bytes, "neither OS discovery nor an injected face may satisfy this contract");
        let replacement = scope.face(family, "Unavailable Native GUI Style");
        assert_eq!((replacement.family.as_str(), replacement.style.as_str()), (family, "Regular"), "nearest-style policy stays truthful");
    }

    fn assert_script_glyphs_have_document_fallback(
        db: &FontDb,
        latin_face_id: u32,
        family: &str,
        text: &str,
        face: &FontFace,
        expected_bytes: &[u8],
    ) {
        for character in text.chars().filter(|character| !character.is_whitespace()) {
            assert_ne!(face.glyph_for(character), 0, "{family} lacks U+{:04X} ({character})", u32::from(character));
            assert!(
                db.fallback_for(character, latin_face_id, None).is_some_and(|fallback| {
                    fallback.family == family
                        && fallback.style == "Regular"
                        && fallback.source == FontSource::Bundled
                        && fallback.data() == expected_bytes
                        && fallback.glyph_for(character) != 0
                }),
                "document fallback must use the canonical {family} Regular face for {character}"
            );
        }
    }
}
