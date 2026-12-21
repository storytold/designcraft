//! Synthetic fonts for tests (here and in dependent crates, through the `testing` feature).

use skrifa::MetadataProvider;

/// A font named `family` (style Regular) that maps exactly `chars`, all to one glyph (`X`): the bundled
/// Source Sans 3 Regular with its `name` and `cmap` tables replaced. Stands in for a font that
/// isn't installed (a system CJK font on a machine without it). `None` only if the bundled font
/// can't be read.
pub fn font_with(family: &str, chars: &[char]) -> Option<Vec<u8>> {
    font_with_glyph(family, chars, 'X')
}

/// [`font_with`], drawing every character as Source Sans 3's `glyph` (two fonts of one name that
/// set the same text differently).
pub fn font_with_glyph(family: &str, chars: &[char], glyph: char) -> Option<Vec<u8>> {
    let glyphs: Vec<(char, char)> = chars.iter().map(|c| (*c, glyph)).collect();
    font_mapping(family, &glyphs)
}

/// [`font_with`], mapping each character of `glyphs` to Source Sans 3's glyph for the character
/// paired with it (`('一', 'X')` draws 一 as X), so characters can have glyphs (and metrics) of
/// their own. `None` if the bundled font can't be read or lacks a glyph asked for.
pub fn font_mapping(family: &str, glyphs: &[(char, char)]) -> Option<Vec<u8>> {
    font_mapping_encoded(family, glyphs, 10)
}

/// [`font_mapping`] as a symbol font (Webdings, Wingdings): its `cmap` subtable is the Windows
/// symbol one (3,0), whose characters a font keeps at U+F020–U+F0FF and which a lookup of a
/// byte (`4`) also reaches at U+F000 plus the byte.
pub fn symbol_font_mapping(family: &str, glyphs: &[(char, char)]) -> Option<Vec<u8>> {
    font_mapping_encoded(family, glyphs, 0)
}

/// [`font_mapping`] with its one `cmap` subtable under Windows encoding `encoding`.
fn font_mapping_encoded(family: &str, glyphs: &[(char, char)], encoding: u16) -> Option<Vec<u8>> {
    let base = *crate::bundled().first()?;
    let base_cmap = skrifa::FontRef::new(base).ok()?.charmap();
    let mut map: Vec<(u32, u32)> = glyphs.iter().map(|(c, g)| Some((*c as u32, base_cmap.map(*g)?.to_u32()))).collect::<Option<_>>()?;
    map.sort_unstable();
    map.dedup_by_key(|m| m.0);
    let mut tables = tables_of(base)?;
    tables.retain(|(tag, _)| tag != b"name" && tag != b"cmap");

    // `name`: format 0, family (1), subfamily (2) and PostScript name (6), Windows Unicode English.
    let ps: String = family.chars().filter(char::is_ascii_alphanumeric).chain("-Regular".chars()).collect();
    let strings: Vec<Vec<u8>> = [family, "Regular", &ps].iter().map(|s| s.encode_utf16().flat_map(u16::to_be_bytes).collect()).collect();
    let mut name = Vec::new();
    for v in [0u16, 3, 6 + 3 * 12] {
        name.extend_from_slice(&v.to_be_bytes());
    }
    let mut at = 0usize;
    for (id, s) in [1u16, 2, 6].iter().zip(&strings) {
        for v in [3u16, 1, 0x409, *id, u16::try_from(s.len()).ok()?, u16::try_from(at).ok()?] {
            name.extend_from_slice(&v.to_be_bytes());
        }
        at += s.len();
    }
    strings.iter().for_each(|s| name.extend_from_slice(s));
    tables.push((*b"name", name));

    // `cmap`: one format 12 subtable (Windows, `encoding`), one group per character.
    let sub_len = u32::try_from(16 + 12 * map.len()).ok()?;
    let mut cmap = Vec::new();
    for v in [0u16, 1, 3, encoding] {
        cmap.extend_from_slice(&v.to_be_bytes());
    }
    cmap.extend_from_slice(&12u32.to_be_bytes());
    cmap.extend_from_slice(&12u16.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes());
    for v in [sub_len, 0, u32::try_from(map.len()).ok()?] {
        cmap.extend_from_slice(&v.to_be_bytes());
    }
    for (cp, gid) in map {
        for v in [cp, cp, gid] {
            cmap.extend_from_slice(&v.to_be_bytes());
        }
    }
    tables.push((*b"cmap", cmap));
    assemble(base, tables)
}

/// [`font_with`] for an optical-size face: typographic names `family` / `style` (name IDs 16 and
/// 17) and WWS names `wws_family` / `wws_style` (IDs 21 and 22), the way InDesign names it
/// ("Kepler Std" / "Light Display" and "Kepler Std Display" / "Light"). `None` if the bundled font
/// can't be read.
pub fn font_with_wws(family: &str, style: &str, wws_family: &str, wws_style: &str, chars: &[char]) -> Option<Vec<u8>> {
    font_with_names(&[(1, family), (2, style), (16, family), (17, style), (21, wws_family), (22, wws_style)], chars)
}

/// [`font_with`] whose name table holds exactly `entries`: (name ID, Windows English name).
pub fn font_with_names(entries: &[(u16, &str)], chars: &[char]) -> Option<Vec<u8>> {
    let base = font_with(entries.first()?.1, chars)?;
    let count = u16::try_from(entries.len()).ok()?;
    let mut name = Vec::new();
    for v in [0u16, count, 6 + count * 12] {
        name.extend_from_slice(&v.to_be_bytes());
    }
    let mut at = 0usize;
    for &(id, s) in entries {
        let len = s.encode_utf16().count() * 2;
        for v in [3u16, 1, 0x409, id, u16::try_from(len).ok()?, u16::try_from(at).ok()?] {
            name.extend_from_slice(&v.to_be_bytes());
        }
        at += len;
    }
    entries.iter().for_each(|(_, s)| name.extend(s.encode_utf16().flat_map(u16::to_be_bytes)));
    with_tables(&base, vec![(*b"name", name)])
}

/// `font` with an `fvar` table: `axes` are (tag, min, default, max, axis name id) and `instances`
/// are (subfamily name id, PostScript name id, one user coordinate per axis). Version 1.0, with
/// the optional `postScriptNameID` present only when some instance names one.
pub fn with_fvar(font: &[u8], axes: &[([u8; 4], f32, f32, f32, u16)], instances: &[(u16, Option<u16>, Vec<f32>)]) -> Option<Vec<u8>> {
    let fixed = |v: f32| ((v * 65536.0).round() as i32).to_be_bytes();
    let any_ps = instances.iter().any(|(_, ps, _)| ps.is_some());
    let axis_count = u16::try_from(axes.len()).ok()?;
    let instance_size = axis_count.checked_mul(4)?.checked_add(if any_ps { 6 } else { 4 })?;
    let mut t = Vec::new();
    for v in [1u16, 0, 16, 2, axis_count, 20, u16::try_from(instances.len()).ok()?, instance_size] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    for (tag, min, def, max, name_id) in axes {
        t.extend_from_slice(tag);
        t.extend_from_slice(&fixed(*min));
        t.extend_from_slice(&fixed(*def));
        t.extend_from_slice(&fixed(*max));
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&name_id.to_be_bytes());
    }
    for (subfamily, ps, coords) in instances {
        if coords.len() != axes.len() {
            return None;
        }
        t.extend_from_slice(&subfamily.to_be_bytes());
        t.extend_from_slice(&0u16.to_be_bytes());
        coords.iter().for_each(|v| t.extend_from_slice(&fixed(*v)));
        if any_ps {
            // 0xFFFF is "no PostScript name" in `fvar`; 0 is the copyright notice's name id, so
            // writing 0 made an instance look as though it named itself (noted in review).
            t.extend_from_slice(&ps.unwrap_or(0xFFFF).to_be_bytes());
        }
    }
    with_tables(font, vec![(*b"fvar", t)])
}

/// Every table of the font file `font`: (tag, bytes).
fn tables_of(font: &[u8]) -> Option<Vec<([u8; 4], Vec<u8>)>> {
    let be16 = |b: &[u8], at: usize| b.get(at..at + 2).and_then(|s| s.try_into().ok()).map(u16::from_be_bytes);
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let mut tables = Vec::new();
    for r in 0..usize::from(be16(font, 4)?) {
        let rec = 12 + r * 16;
        let tag: [u8; 4] = font.get(rec..rec + 4)?.try_into().ok()?;
        let (offset, len) = (be32(font, rec + 8)? as usize, be32(font, rec + 12)? as usize);
        tables.push((tag, font.get(offset..offset.checked_add(len)?)?.to_vec()));
    }
    Some(tables)
}

/// A font file of `tables`, with the sfnt version of `font`: the table directory (sorted by tag),
/// then the tables, each 4-byte aligned.
fn assemble(font: &[u8], mut tables: Vec<([u8; 4], Vec<u8>)>) -> Option<Vec<u8>> {
    tables.sort_by_key(|t| t.0);
    let n = u16::try_from(tables.len()).ok()?;
    let pow = 1u16 << (15 - n.leading_zeros().min(15));
    let mut out = font.get(0..4)?.to_vec();
    for v in [n, pow * 16, pow.trailing_zeros() as u16, n * 16 - pow * 16] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&u32::try_from(offset).ok()?.to_be_bytes());
        out.extend_from_slice(&u32::try_from(data.len()).ok()?.to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

/// `font` with `tables` added, each replacing the table of its tag. `None` if `font` can't be read.
fn with_tables(font: &[u8], tables: Vec<([u8; 4], Vec<u8>)>) -> Option<Vec<u8>> {
    let mut all = tables_of(font)?;
    all.retain(|(tag, _)| !tables.iter().any(|(t, _)| t == tag));
    all.extend(tables);
    assemble(font, all)
}

/// `font` made an AAT font: an empty `morx` table (version 2, no chains) added or replacing its
/// own. `None` if `font` can't be read.
pub fn with_morx(font: &[u8]) -> Option<Vec<u8>> {
    with_tables(font, vec![(*b"morx", vec![0, 2, 0, 0, 0, 0, 0, 0])])
}

/// `font` without its `tag` table (no `GDEF`: a font that classes no glyphs). `None` if `font` can't be read.
pub fn without_table(font: &[u8], tag: [u8; 4]) -> Option<Vec<u8>> {
    let mut tables = tables_of(font)?;
    tables.retain(|(t, _)| *t != tag);
    assemble(font, tables)
}

/// `font` with vertical metrics: a `vhea` table and a `vmtx` table that give every glyph `default`
/// (advance down the line, top side bearing), except the glyphs `overrides` lists (glyph id,
/// advance, top side bearing). Every glyph has a long metric. `None` if `font` can't be read.
pub fn with_vmtx(font: &[u8], default: (u16, i16), overrides: &[(u16, u16, i16)]) -> Option<Vec<u8>> {
    use skrifa::raw::TableProvider;
    let glyphs = skrifa::FontRef::new(font).ok()?.maxp().ok()?.num_glyphs();
    let mut vmtx = Vec::with_capacity(usize::from(glyphs) * 4);
    let mut max_advance = 0;
    for gid in 0..glyphs {
        let (advance, tsb) = overrides.iter().find(|o| o.0 == gid).map_or(default, |o| (o.1, o.2));
        max_advance = max_advance.max(advance);
        vmtx.extend_from_slice(&advance.to_be_bytes());
        vmtx.extend_from_slice(&tsb.to_be_bytes());
    }
    // `vhea` 1.1: typo ascender, descender and line gap, advanceHeightMax, minTop/BottomSideBearing,
    // yMaxExtent, caret slope rise and run, caret offset, four reserved, metricDataFormat and
    // numOfLongVerMetrics (at byte 34).
    let mut vhea = 0x0001_1000_u32.to_be_bytes().to_vec();
    for v in [500i16, -500, 0] {
        vhea.extend_from_slice(&v.to_be_bytes());
    }
    vhea.extend_from_slice(&max_advance.to_be_bytes());
    for v in [0i16, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0] {
        vhea.extend_from_slice(&v.to_be_bytes());
    }
    vhea.extend_from_slice(&glyphs.to_be_bytes());
    with_tables(font, vec![(*b"vhea", vhea), (*b"vmtx", vmtx)])
}

/// `font` with a `VORG` table: every glyph's vertical origin is `default` above its baseline,
/// except the glyphs `overrides` lists (glyph id, origin). `None` if `font` can't be read.
pub fn with_vorg(font: &[u8], default: i16, overrides: &[(u16, i16)]) -> Option<Vec<u8>> {
    let mut entries = overrides.to_vec();
    entries.sort_unstable_by_key(|e| e.0);
    entries.dedup_by_key(|e| e.0);
    let mut vorg = Vec::new();
    for v in [1u16, 0] {
        vorg.extend_from_slice(&v.to_be_bytes());
    }
    vorg.extend_from_slice(&default.to_be_bytes());
    vorg.extend_from_slice(&u16::try_from(entries.len()).ok()?.to_be_bytes());
    for (gid, y) in entries {
        vorg.extend_from_slice(&gid.to_be_bytes());
        vorg.extend_from_slice(&y.to_be_bytes());
    }
    with_tables(font, vec![(*b"VORG", vorg)])
}

/// `font` with a `BASE` table whose horizontal axis gives the default script the `baselines`
/// (tag, coordinate in font units). `None` if `font` can't be read.
pub fn with_base(font: &[u8], baselines: &[([u8; 4], i16)]) -> Option<Vec<u8>> {
    let mut lines = baselines.to_vec();
    lines.sort_unstable_by_key(|l| l.0);
    lines.dedup_by_key(|l| l.0);
    let n = u16::try_from(lines.len()).ok()?;
    let u16s = |out: &mut Vec<u8>, vs: &[u16]| vs.iter().for_each(|v| out.extend_from_slice(&v.to_be_bytes()));
    // Header (version 1.0, horizontal axis at 8), the axis (tag list at 4, script list after it),
    // the tag list, one `DFLT` script record, its BaseScript (values at 6) and the BaseValues
    // with one format-1 BaseCoord per baseline.
    let mut base = Vec::new();
    u16s(&mut base, &[1, 0, 8, 0]);
    u16s(&mut base, &[4, 4 + 2 + 4 * n]);
    u16s(&mut base, &[n]);
    lines.iter().for_each(|(tag, _)| base.extend_from_slice(tag));
    u16s(&mut base, &[1]);
    base.extend_from_slice(b"DFLT");
    u16s(&mut base, &[8, 6, 0, 0]);
    u16s(&mut base, &[0, n]);
    for k in 0..n {
        u16s(&mut base, &[4 + 2 * n + 4 * k]);
    }
    for (_, y) in &lines {
        u16s(&mut base, &[1]);
        base.extend_from_slice(&y.to_be_bytes());
    }
    with_tables(font, vec![(*b"BASE", base)])
}

/// `font` with its OS/2 `fsType` (embedding licence bits) set to `fs_type`. `None` if the font has
/// no OS/2 table.
pub fn with_fs_type(mut font: Vec<u8>, fs_type: u16) -> Option<Vec<u8>> {
    let tables = usize::from(u16::from_be_bytes(font.get(4..6)?.try_into().ok()?));
    let rec = (0..tables).map(|r| 12 + r * 16).find(|rec| font.get(*rec..rec + 4) == Some(b"OS/2"))?;
    let offset = u32::from_be_bytes(font.get(rec + 8..rec + 12)?.try_into().ok()?) as usize;
    font.get_mut(offset + 8..offset + 10)?.copy_from_slice(&fs_type.to_be_bytes());
    Some(font)
}

/// Offset and length of table `tag` in `font`'s table directory, and where its record is.
fn table(font: &[u8], tag: &[u8; 4]) -> Option<(usize, usize, usize)> {
    let tables = usize::from(u16::from_be_bytes(font.get(4..6)?.try_into().ok()?));
    let rec = (0..tables).map(|r| 12 + r * 16).find(|rec| font.get(*rec..rec + 4) == Some(tag))?;
    let offset = u32::from_be_bytes(font.get(rec + 8..rec + 12)?.try_into().ok()?) as usize;
    let len = u32::from_be_bytes(font.get(rec + 12..rec + 16)?.try_into().ok()?) as usize;
    Some((rec, offset, len))
}

/// `font` with table `tag` cut to `len` bytes (its directory length; the bytes stay). `None` if
/// the font has no such table.
pub fn with_table_len(mut font: Vec<u8>, tag: &[u8; 4], len: u32) -> Option<Vec<u8>> {
    let (rec, _, _) = table(&font, tag)?;
    font.get_mut(rec + 12..rec + 16)?.copy_from_slice(&len.to_be_bytes());
    Some(font)
}

/// `font` with the big-endian `u16` at byte `at` of table `tag` set to `value`. `None` if the font
/// has no such table or it is too short.
pub fn with_table_u16(mut font: Vec<u8>, tag: &[u8; 4], at: usize, value: u16) -> Option<Vec<u8>> {
    let (_, offset, len) = table(&font, tag)?;
    if at + 2 > len {
        return None;
    }
    font.get_mut(offset + at..offset + at + 2)?.copy_from_slice(&value.to_be_bytes());
    Some(font)
}

/// `font` (a TrueType font) with an empty `.notdef`: glyph 0's `loca` entry starts where it ends,
/// so the glyph has no outline. `None` if the font has no `head`/`loca` tables.
pub fn with_empty_notdef(font: Vec<u8>) -> Option<Vec<u8>> {
    empty_outline(font, 0)
}

/// `font` with the glyph mapped from `c` left blank, preserving its ID and horizontal metrics.
/// This makes two faces set identical glyph positions while painting different pixels.
pub fn with_empty_glyph(font: Vec<u8>, c: char) -> Option<Vec<u8>> {
    let gid = skrifa::FontRef::new(&font).ok()?.charmap().map(c)?.to_u32() as usize;
    empty_outline(font, gid)
}

fn empty_outline(mut font: Vec<u8>, gid: usize) -> Option<Vec<u8>> {
    let (_, head, _) = table(&font, b"head")?;
    let long = font.get(head + 50..head + 52)? != [0, 0];
    let (_, loca, len) = table(&font, b"loca")?;
    let width = if long { 4 } else { 2 };
    let at = gid.checked_mul(width)?;
    if at.checked_add(2 * width)? > len {
        return None;
    }
    let end = font.get(loca + at + width..loca + at + 2 * width)?.to_vec();
    font.get_mut(loca + at..loca + at + width)?.copy_from_slice(&end);
    Some(font)
}

/// `font` with its `name` table replaced by `records`: (platform, encoding, language, name id,
/// text). Text is written as UTF-16BE on the Unicode and Windows platforms, as its bytes on the
/// Macintosh platform. `None` if `font` can't be read.
pub fn with_names(font: &[u8], records: &[(u16, u16, u16, u16, &str)]) -> Option<Vec<u8>> {
    let strings: Vec<Vec<u8>> =
        records.iter().map(|r| if r.0 == 1 { r.4.as_bytes().to_vec() } else { r.4.encode_utf16().flat_map(u16::to_be_bytes).collect() }).collect();
    let count = u16::try_from(records.len()).ok()?;
    let mut name = Vec::new();
    for v in [0u16, count, 6 + 12 * count] {
        name.extend_from_slice(&v.to_be_bytes());
    }
    let mut at = 0usize;
    for (r, s) in records.iter().zip(&strings) {
        for v in [r.0, r.1, r.2, r.3, u16::try_from(s.len()).ok()?, u16::try_from(at).ok()?] {
            name.extend_from_slice(&v.to_be_bytes());
        }
        at += s.len();
    }
    strings.iter().for_each(|s| name.extend_from_slice(s));
    with_tables(font, vec![(*b"name", name)])
}

/// `font` with its OS/2 `ulCodePageRange1` and `ulCodePageRange2` set (the font's OS/2 table must
/// be version 1 or later). `None` if it has none.
pub fn with_code_pages(font: Vec<u8>, range1: u32, range2: u32) -> Option<Vec<u8>> {
    let font = with_table_u16(font, b"OS/2", 78, (range1 >> 16) as u16)?;
    let font = with_table_u16(font, b"OS/2", 80, range1 as u16)?;
    let font = with_table_u16(font, b"OS/2", 82, (range2 >> 16) as u16)?;
    with_table_u16(font, b"OS/2", 84, range2 as u16)
}

/// `font` with a `meta` table holding `dlng` and `slng` script and language tag lists (as written,
/// comma-separated), each when given. `None` if `font` can't be read.
pub fn with_meta(font: &[u8], dlng: Option<&str>, slng: Option<&str>) -> Option<Vec<u8>> {
    let maps: Vec<(&[u8; 4], &str)> = [(b"dlng", dlng), (b"slng", slng)].into_iter().filter_map(|(t, v)| Some((t, v?))).collect();
    let count = u32::try_from(maps.len()).ok()?;
    let mut meta = Vec::new();
    for v in [1u32, 0, 0, count] {
        meta.extend_from_slice(&v.to_be_bytes());
    }
    let mut at = 16 + 12 * maps.len();
    for (tag, v) in &maps {
        meta.extend_from_slice(*tag);
        meta.extend_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
        meta.extend_from_slice(&u32::try_from(v.len()).ok()?.to_be_bytes());
        at += v.len();
    }
    maps.iter().for_each(|(_, v)| meta.extend_from_slice(v.as_bytes()));
    with_tables(font, vec![(*b"meta", meta)])
}

/// The first face of the font `bytes` as if installed from `path` (which isn't read).
#[cfg(not(target_arch = "wasm32"))]
pub fn installed_face(bytes: Vec<u8>, path: std::path::PathBuf) -> Option<crate::FontFace> {
    crate::FontDb::with_font_dirs(vec![]).new_faces(bytes, crate::FontSource::Installed(path)).into_iter().next()
}

/// A synthetic weight-variable font with Regular and SemiBold named instances, using bundled outlines.
/// Only discovery is variable; the outlines do not change with weight.
pub fn variable_font(family: &str) -> Option<Vec<u8>> {
    let base =
        font_with_names(&[(1, family), (2, "Regular"), (6, "SyntheticVF-Regular"), (256, "Weight"), (257, "Regular"), (258, "SemiBold")], &['X'])?;
    // fvar 1.0: one weight axis and two named instances, without PostScript name IDs.
    let mut fvar = Vec::new();
    for v in [1u16, 0, 16, 2, 1, 20, 2, 8] {
        fvar.extend_from_slice(&v.to_be_bytes());
    }
    fvar.extend_from_slice(b"wght");
    for v in [100i32 << 16, 400 << 16, 900 << 16] {
        fvar.extend_from_slice(&v.to_be_bytes());
    }
    for v in [0u16, 256] {
        fvar.extend_from_slice(&v.to_be_bytes());
    }
    for (id, weight) in [(257u16, 400i32), (258, 600)] {
        fvar.extend_from_slice(&id.to_be_bytes());
        fvar.extend_from_slice(&0u16.to_be_bytes());
        fvar.extend_from_slice(&(weight << 16).to_be_bytes());
    }
    with_tables(&base, vec![(*b"fvar", fvar)])
}

/// A CFF1 INDEX with 4-byte offsets (`count == 0` writes just the 2-byte count).
fn cff_index(items: &[&[u8]]) -> Option<Vec<u8>> {
    let count = u16::try_from(items.len()).ok()?;
    let mut out = count.to_be_bytes().to_vec();
    if count == 0 {
        return Some(out);
    }
    out.push(4);
    let mut offset = 1u32;
    out.extend_from_slice(&offset.to_be_bytes());
    for item in items {
        offset = offset.checked_add(u32::try_from(item.len()).ok()?)?;
        out.extend_from_slice(&offset.to_be_bytes());
    }
    for item in items {
        out.extend_from_slice(item);
    }
    Some(out)
}

/// Push a CFF1 5-byte integer operand (`29` + 4-byte BE i32) so DICT lengths stay fixed.
fn cff_i32(out: &mut Vec<u8>, v: i32) {
    out.push(29);
    out.extend_from_slice(&v.to_be_bytes());
}

/// Minimal `post` version 3.0 table (carries no PostScript glyph names).
fn post_v3() -> Vec<u8> {
    let mut post = vec![0u8; 32];
    post[1] = 3;
    post
}

/// `font` with its `post` table replaced by version 3.0 (no glyph names). `None` if unreadable.
pub fn with_post_v3(font: &[u8]) -> Option<Vec<u8>> {
    with_tables(font, vec![(*b"post", post_v3())])
}

/// `font` with a `post` version 2.0 table carrying `indices` (one per glyph) and raw Pascal-string
/// payloads `custom` (indexed from 258). Allows injecting non-ASCII or empty strings in tests.
#[cfg(test)]
pub(crate) fn with_post_v2(font: &[u8], indices: &[u16], custom: &[&[u8]]) -> Option<Vec<u8>> {
    let mut post = vec![0u8; 32];
    post[1] = 2;
    post.extend_from_slice(&u16::try_from(indices.len()).ok()?.to_be_bytes());
    for &idx in indices {
        post.extend_from_slice(&idx.to_be_bytes());
    }
    for s in custom {
        post.push(u8::try_from(s.len()).ok()?);
        post.extend_from_slice(s);
    }
    with_tables(font, vec![(*b"post", post)])
}

/// `font` made into a synthetic CID-keyed CFF font: adds a minimal `CFF ` table (ROS
/// Adobe-Identity-0, FDArray, FDSelect, Format 0 charset) and a `post` v3.0 table. Each glyph
/// `gid >= 1` receives its CID from `overrides`, or `gid` when omitted. `None` if unreadable.
pub fn with_cid_cff(font: &[u8], overrides: &[(u16, u16)]) -> Option<Vec<u8>> {
    use skrifa::raw::TableProvider;
    let num_glyphs = skrifa::FontRef::new(font).ok()?.maxp().ok()?.num_glyphs().max(1);
    let mut charset = Vec::with_capacity(1 + usize::from(num_glyphs.saturating_sub(1)) * 2);
    charset.push(0); // Format 0
    for gid in 1..num_glyphs {
        let cid = overrides.iter().find(|&&(g, _)| g == gid).map_or(gid, |&(_, c)| c);
        charset.extend_from_slice(&cid.to_be_bytes());
    }
    build_cid_cff(font, num_glyphs, &charset)
}

/// [`with_cid_cff`] with an explicit raw CFF charset payload (e.g. Format 1 or 2 ranges) and
/// explicit `num_glyphs` charstrings.
#[cfg(test)]
pub(crate) fn with_cid_cff_raw_charset(font: &[u8], num_glyphs: u16, charset: &[u8]) -> Option<Vec<u8>> {
    build_cid_cff(font, num_glyphs.max(1), charset)
}

fn build_cid_cff(font: &[u8], num_glyphs: u16, charset: &[u8]) -> Option<Vec<u8>> {
    let name_idx = cff_index(&[b"SyntheticCID"])?;
    let str_idx = cff_index(&[b"Adobe", b"Identity"])?;
    let gsubr_idx = cff_index(&[])?;
    let endchar: &[u8] = &[14];
    let charstring_items = vec![endchar; usize::from(num_glyphs)];
    let cs_idx = cff_index(&charstring_items)?;
    let fd_select = [3u8, 0, 1, 0, 0, 0, (num_glyphs >> 8) as u8, num_glyphs as u8];

    // Top DICT layout with fixed 5-byte integer operands (3 + 1 + 1 + 1 + 1 = 7 ints, 8 op bytes).
    let make_top_dict = |charset_off: i32, cs_off: i32, fda_off: i32, fds_off: i32| {
        let mut d = Vec::with_capacity(43);
        // ROS: SID 391 ("Adobe"), SID 392 ("Identity"), supplement 0
        cff_i32(&mut d, 391);
        cff_i32(&mut d, 392);
        cff_i32(&mut d, 0);
        d.extend_from_slice(&[12, 30]);
        cff_i32(&mut d, charset_off);
        d.push(15);
        cff_i32(&mut d, cs_off);
        d.push(17);
        cff_i32(&mut d, fda_off);
        d.extend_from_slice(&[12, 36]);
        cff_i32(&mut d, fds_off);
        d.extend_from_slice(&[12, 37]);
        d
    };
    let top_idx_len = cff_index(&[&make_top_dict(0, 0, 0, 0)])?.len();
    let charset_off = 4 + name_idx.len() + top_idx_len + str_idx.len() + gsubr_idx.len();
    let cs_off = charset_off + charset.len();
    let fda_off = cs_off + cs_idx.len();
    let make_fd = |priv_off: i32| {
        let mut d = Vec::with_capacity(11);
        cff_i32(&mut d, 0);
        cff_i32(&mut d, priv_off);
        d.push(18);
        d
    };
    let fda_len = cff_index(&[&make_fd(0)])?.len();
    let fds_off = fda_off + fda_len;
    let priv_off = fds_off + fd_select.len();
    let top_idx = cff_index(&[&make_top_dict(
        i32::try_from(charset_off).ok()?,
        i32::try_from(cs_off).ok()?,
        i32::try_from(fda_off).ok()?,
        i32::try_from(fds_off).ok()?,
    )])?;
    let fda_idx = cff_index(&[&make_fd(i32::try_from(priv_off).ok()?)])?;

    let mut cff = vec![1u8, 0, 4, 4];
    cff.extend_from_slice(&name_idx);
    cff.extend_from_slice(&top_idx);
    cff.extend_from_slice(&str_idx);
    cff.extend_from_slice(&gsubr_idx);
    cff.extend_from_slice(charset);
    cff.extend_from_slice(&cs_idx);
    cff.extend_from_slice(&fda_idx);
    cff.extend_from_slice(&fd_select);
    with_tables(font, vec![(*b"CFF ", cff), (*b"post", post_v3())])
}

/// `font` with a minimal name-keyed `CFF ` table and `post` v3.0: each glyph `gid >= 1` listed in
/// `overrides` gets that PostScript name via the CFF String INDEX, others get standard SID 1
/// (`"space"`). `None` if unreadable.
pub fn with_name_cff(font: &[u8], overrides: &[(u16, &str)]) -> Option<Vec<u8>> {
    use skrifa::raw::TableProvider;
    let num_glyphs = skrifa::FontRef::new(font).ok()?.maxp().ok()?.num_glyphs().max(1);
    let strings: Vec<&[u8]> = overrides.iter().map(|&(_, s)| s.as_bytes()).collect();
    let mut charset = Vec::with_capacity(1 + usize::from(num_glyphs.saturating_sub(1)) * 2);
    charset.push(0); // Format 0
    for gid in 1..num_glyphs {
        let sid = overrides.iter().position(|&(g, _)| g == gid).and_then(|i| u16::try_from(391 + i).ok()).unwrap_or(1);
        charset.extend_from_slice(&sid.to_be_bytes());
    }
    build_name_cff(font, num_glyphs, &strings, &charset)
}

/// [`with_name_cff`] with explicit custom strings and a raw CFF charset payload (e.g. Format 1 or
/// 2 ranges).
#[cfg(test)]
pub(crate) fn with_name_cff_raw_charset(font: &[u8], num_glyphs: u16, strings: &[&[u8]], charset: &[u8]) -> Option<Vec<u8>> {
    build_name_cff(font, num_glyphs.max(1), strings, charset)
}

fn build_name_cff(font: &[u8], num_glyphs: u16, strings: &[&[u8]], charset: &[u8]) -> Option<Vec<u8>> {
    let name_idx = cff_index(&[b"SyntheticCFF"])?;
    let str_idx = cff_index(strings)?;
    let gsubr_idx = cff_index(&[])?;
    let endchar: &[u8] = &[14];
    let charstring_items = vec![endchar; usize::from(num_glyphs)];
    let cs_idx = cff_index(&charstring_items)?;

    let make_top_dict = |charset_off: i32, cs_off: i32, priv_off: i32| {
        let mut d = Vec::with_capacity(23);
        cff_i32(&mut d, charset_off);
        d.push(15);
        cff_i32(&mut d, cs_off);
        d.push(17);
        cff_i32(&mut d, 0);
        cff_i32(&mut d, priv_off);
        d.push(18);
        d
    };
    let top_idx_len = cff_index(&[&make_top_dict(0, 0, 0)])?.len();
    let charset_off = 4 + name_idx.len() + top_idx_len + str_idx.len() + gsubr_idx.len();
    let cs_off = charset_off + charset.len();
    let priv_off = cs_off + cs_idx.len();
    let top_idx = cff_index(&[&make_top_dict(i32::try_from(charset_off).ok()?, i32::try_from(cs_off).ok()?, i32::try_from(priv_off).ok()?)])?;

    let mut cff = vec![1u8, 0, 4, 4];
    cff.extend_from_slice(&name_idx);
    cff.extend_from_slice(&top_idx);
    cff.extend_from_slice(&str_idx);
    cff.extend_from_slice(&gsubr_idx);
    cff.extend_from_slice(charset);
    cff.extend_from_slice(&cs_idx);
    with_tables(font, vec![(*b"CFF ", cff), (*b"post", post_v3())])
}
