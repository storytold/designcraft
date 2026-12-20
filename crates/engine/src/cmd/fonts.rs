//! Type › Find/Replace Font: the fonts a document uses (missing ones flagged) and replacing one
//! font with another everywhere — local formatting and style definitions. Type › Reload Fonts:
//! the fonts installed, edited or removed since they were read. DesignCraft's own fonts folder
//! (`<settings folder>/Fonts`, `font.appFolder`).

use std::collections::BTreeMap;
use std::sync::Arc;

use designcraft_doc::{CharAttrs, Document, Story, Styles};
use designcraft_fonts::{FamilyEntry, FamilySource, FontDb, FontFormat, FontGroup, FontSource};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "font.list", "Fonts in Document", [], None, "{} → [{family, style, characters, inStylesOnly (true when only paragraph, character or composite styles no text uses name it; characters 0), missing, styleMissing, source: bundled|installed|app|document|added (null when missing), format: truetype|opentype|variable|color (the family's, as font.families gives it; null when missing), matchStatus: exact|styleSubstitute|missing, resolvedFamily, resolvedStyle, replacementFamily, replacementStyle, fsType, restrictedLicence, bitmapOnly, noSubsetting, editable, previewPrint (the OS/2 fsType embedding bits of the face that sets the text and what they mean; null when missing or the face has no OS/2 table)}] (missing first)", has_doc, |s, _| {
            Ok(Value::Array(list(&s.doc()?.doc)))
        }),
        cmd!(query "font.families", "Font Families", [], None, "{source?: [installed|store|app|bundled|added|document], query?} → [{family (the name a pick stores; with ` (TT)` or ` (OTF)` for a duplicate), label (the name the Font menu shows), group: western|japanese|chineseSimplified|chineseTraditional|korean, styles (how many), format: truetype|opentype|variable|color (of its Regular face, else its first), sources: [installed|store|app|bundled|added|document] (a font store face counts as installed, store and added; an app fonts folder face as installed, app and added), duplicate: TT|OTF|null (a family installed in both technologies as two fonts lists once per technology), added (when its newest font file was added, Unix seconds; null without a file), documentOnly (only the document's own fonts have it)}] the families the active document sees (the shared fonts without a document), in Font menu order. `source` keeps families with a face of any source listed; `query` keeps those the Font menu's search finds", always, families),
        cmd!(
            "font.replace",
            "Find/Replace Font…",
            ["Type"],
            None,
            "{family, style?, toFamily, toStyle?, redefineStyles?: true} — replaces the font in text and (by default) in paragraph and character styles",
            has_doc,
            replace
        ),
        cmd!(
            noundo "font.reload",
            "Reload Fonts",
            ["Type"],
            None,
            "{} — scans the font folders again and reads again the installed font files changed or removed since they were read, then recomposes the open documents → {cataloged, changed: [path]}",
            always,
            reload
        ),
        cmd!(
            query "font.appFolder",
            "App Fonts Folder",
            [],
            None,
            "{} → {path (DesignCraft's own fonts folder, <settings folder>/Fonts, whose fonts every document can use: copy fonts there, then font.reload; null when there is none), exists, available (false in the browser, which has no folder)}",
            always,
            |_, _| Ok(app_folder())
        ),
    ]
}

/// `font.appFolder`: where DesignCraft's own fonts folder is, whether it exists yet, and whether
/// this build has one at all.
fn app_folder() -> Value {
    let path = crate::profile::app_fonts_folder();
    // The app's own folder, wherever an agent's roots are: whether it exists isn't one of its files.
    let exists = path.as_deref().is_some_and(|p| crate::file_access::unconfined(|| crate::io::is_dir(p)));
    let available = path.is_some();
    json!({"path": path.map(|p| p.to_string_lossy().into_owned()), "exists": exists, "available": available})
}

/// `font.list`'s name for where a face came from.
fn source_name(source: &FontSource) -> &'static str {
    match source {
        FontSource::Bundled => "bundled",
        FontSource::Installed(_) => "installed",
        FontSource::App(_) => "app",
        FontSource::Document(_) | FontSource::DocumentContents(_) => "document",
        FontSource::Memory => "added",
    }
}

/// Fonts installed, edited or removed while the app runs (#328, #547): the font database reads
/// them again, then every open document is composed again with what is installed now.
fn reload(s: &mut Session, _: &Value) -> Result<Value> {
    let reloaded = designcraft_fonts::FontDb::global().reload_fonts();
    // A new cache: render jobs still holding the old one can't bring back the old fonts' layout.
    s.cache = Arc::new(designcraft_compose::Cache::new());
    for st in &mut s.docs {
        st.bump_revision();
    }
    Ok(json!({"cataloged": reloaded.cataloged, "changed": reloaded.changed}))
}

/// Every story's text, including table cells and footnotes.
pub(super) fn for_each_story(d: &Document, f: &mut dyn FnMut(&Story)) {
    let mut pending: Vec<&Story> = d.stories.values().map(AsRef::as_ref).collect();
    while let Some(st) = pending.pop() {
        f(st);
        pending.extend(st.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)));
        pending.extend(st.notes.iter().chain(&st.endnotes).map(|n| &n.text));
    }
}

/// Effective document font use shared by the command layer and preflight.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UsedFont {
    pub family: String,
    pub style: String,
    pub characters: usize,
    pub missing: bool,
    pub style_missing: bool,
    pub source: Option<&'static str>,
    /// The family's format (see `font.families`); None when missing.
    pub format: Option<&'static str>,
    pub match_status: &'static str,
    pub resolved_family: String,
    pub resolved_style: String,
    pub replacement_family: String,
    pub replacement_style: String,
    /// The OS/2 `fsType` of the face that sets the text (`resolved_*`); None when missing or the
    /// face has no OS/2 table (as are the bits below).
    pub fs_type: Option<u16>,
    /// Restricted License embedding (bit 1 without bits 2–3).
    pub restricted_licence: Option<bool>,
    /// Bitmap embedding only (bit 9).
    pub bitmap_only: Option<bool>,
    /// No subsetting (bit 8): the font may only be embedded whole.
    pub no_subsetting: Option<bool>,
    /// Editable embedding (bit 3).
    pub editable: Option<bool>,
    /// Preview & Print embedding (bit 2).
    pub preview_print: Option<bool>,
}

fn list(d: &Document) -> Vec<Value> {
    let mut used = FontTally::new();
    for_each_story(d, &mut |st| tally_story(d, st, &mut used));
    let in_text: std::collections::BTreeSet<_> = used.keys().cloned().collect();
    tally_styles(d, &mut used);
    describe_fonts(d, used)
        .into_iter()
        .map(|font| {
            let in_styles_only = !in_text.contains(&(font.family.clone(), font.style.clone()));
            let mut value = json!(font);
            value["inStylesOnly"] = json!(in_styles_only);
            value
        })
        .collect()
}

/// Add (with no characters) the fonts that paragraph, character and composite styles name, so
/// that a font only an unused style sets is listed, and can be replaced, too. A style is listed
/// under the font style it resolves to, which is what `font.replace` matches it by.
fn tally_styles(d: &Document, used: &mut FontTally) {
    let styles = &d.styles;
    let paragraph = styles.paragraph.iter().filter_map(|ps| Some((ps.chars.font_family.clone()?, para_font_style(styles, &ps.name))));
    // A character style that sets no font style takes it from the paragraph it is used in, so no
    // font style row stands for it: it is left out here, and `font.replace` without a style
    // still changes it.
    let character = styles.character.iter().filter_map(|cs| Some((cs.chars.font_family.clone()?, char_font_style(styles, &cs.name)?)));
    for (family, style) in paragraph.chain(character) {
        if let Some(composite) = styles.composite_font(&family) {
            for e in &composite.entries {
                used.entry((e.family.clone(), e.style.clone())).or_default();
            }
        } else {
            used.entry((family, style)).or_default();
        }
    }
}

/// The font style paragraph style `name` resolves to, through its Based On chain.
fn para_font_style(styles: &Styles, name: &str) -> String {
    styles.resolve_para_style(name).1.font_style
}

/// The font style character style `name` sets, through its Based On chain; None when none does
/// (the style then takes it from the paragraph it is used in).
fn char_font_style(styles: &Styles, name: &str) -> Option<String> {
    styles.char_style_attrs(name).font_style
}

pub(super) type FontTally = BTreeMap<(String, String), (usize, std::collections::BTreeSet<char>)>;

/// Count the characters of every run of one story against the font each resolves to.
fn tally_story(d: &Document, st: &Story, used: &mut FontTally) {
    tally_range(d, st, 0..st.text.len(), used);
}

/// Count the characters in the byte range `within` of a story against the font each resolves to;
/// a composite font counts each character under the font of its entry. An empty paragraph counts
/// the font of its mark, which still sets its line.
pub(super) fn tally_range(d: &Document, st: &Story, within: std::ops::Range<usize>, used: &mut FontTally) {
    let to_end = within.end >= st.text.len();
    for (pi, r) in st.para_ranges().iter().enumerate() {
        let Some(para) = st.paras.get(pi) else { continue };
        let (_, base) = d.styles.resolve_para(para);
        let mark = r.is_empty() && within.start <= r.start && (r.start < within.end || to_end);
        for (rr, fmt) in st.runs() {
            let start = rr.start.max(r.start).max(within.start);
            let text = st.text.get(start..rr.end.min(r.end).min(within.end).max(start)).unwrap_or("");
            if text.is_empty() && !(mark && rr.contains(&r.start)) {
                continue;
            }
            let p = d.styles.resolve_char(&base, fmt);
            if let Some(f) = d.styles.composite_font(&p.font_family) {
                for c in text.chars() {
                    if let Some(e) = f.entry(c) {
                        let entry = used.entry((e.family.clone(), e.style.clone())).or_default();
                        entry.0 += 1;
                        entry.1.insert(c);
                    }
                }
            } else {
                let entry = used.entry((p.font_family, p.font_style)).or_default();
                entry.0 += text.chars().count();
                entry.1.extend(text.chars());
            }
        }
    }
}

pub(super) fn used_fonts(d: &Document) -> Vec<UsedFont> {
    let mut used = FontTally::new();
    for_each_story(d, &mut |st| tally_story(d, st, &mut used));
    describe_fonts(d, used)
}

/// The tallied fonts as this document's fonts resolve them: missing, a substitute style, or the
/// face itself (missing ones first).
pub(super) fn describe_fonts(d: &Document, used: FontTally) -> Vec<UsedFont> {
    let db = designcraft_fonts::FontDb::global().scoped(d.font_scope);
    let mut out: Vec<UsedFont> = used
        .into_iter()
        .map(|((family, style), (n, characters))| {
            let missing = !db.has_family(&family);
            let style_missing = !missing && !db.has_style(&family, &style);
            let resolved = db.face(&family, &style);
            let characters: Vec<char> = characters.into_iter().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).collect();
            let replacement = db.replacement_face(&family, &style, &characters);
            let fs_type = (!missing).then(|| resolved.fs_type()).flatten();
            let bit = |mask: u16| fs_type.map(|t| t & mask != 0);
            let source = (!missing).then(|| source_name(&db.face(&family, &style).source));
            let format = (!missing).then(|| db.family_format(&family)).flatten().map(format_name);
            UsedFont {
                family,
                style,
                characters: n,
                missing,
                style_missing,
                source,
                format,
                match_status: if missing {
                    "missing"
                } else if style_missing {
                    "styleSubstitute"
                } else {
                    "exact"
                },
                resolved_family: resolved.family.clone(),
                resolved_style: resolved.style.clone(),
                replacement_family: replacement.family.clone(),
                replacement_style: replacement.style.clone(),
                fs_type,
                restricted_licence: fs_type.map(|_| resolved.restricted_licence()),
                bitmap_only: bit(0x0200),
                no_subsetting: bit(0x0100),
                editable: bit(0x0008),
                preview_print: bit(0x0004),
            }
        })
        .collect();
    out.sort_by_key(|font| !(font.missing || font.style_missing));
    out
}

/// The families the active document sees, as `font.families` describes them.
fn families(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "font.families";
    let sources: Vec<FamilySource> = match p.get("source") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| {
                name.as_str()
                    .and_then(FamilySource::from_name)
                    .ok_or_else(|| bad(ID, format!("unknown source {name}: use installed, store, app, bundled, added or document")))
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(ID, "`source` is a list of sources")),
    };
    let query = str_param(p, "query").unwrap_or("");
    let scope = s.doc().map_or(0, |st| st.doc.font_scope);
    let entries = FontDb::global().scoped(scope).family_entries(s.prefs.show_font_names_in_english);
    let kept = |e: &&FamilyEntry| (sources.is_empty() || sources.iter().any(|source| e.has_source(*source))) && e.matches(query);
    Ok(Value::Array(entries.iter().filter(kept).map(family_json).collect()))
}

fn family_json(e: &FamilyEntry) -> Value {
    json!({
        "family": e.family,
        "label": e.label,
        "group": group_name(e.group),
        "styles": e.styles,
        "format": format_name(e.format),
        "sources": e.sources.iter().map(|source| source.name()).collect::<Vec<_>>(),
        "duplicate": e.duplicate.map(|t| t.suffix()),
        "added": e.added,
        "documentOnly": e.document_only,
    })
}

fn format_name(format: FontFormat) -> &'static str {
    match format {
        FontFormat::TrueType => "truetype",
        FontFormat::OpenType => "opentype",
        FontFormat::Variable => "variable",
        FontFormat::Color => "color",
    }
}

fn group_name(group: FontGroup) -> &'static str {
    match group {
        FontGroup::Western => "western",
        FontGroup::Japanese => "japanese",
        FontGroup::ChineseSimplified => "chineseSimplified",
        FontGroup::ChineseTraditional => "chineseTraditional",
        FontGroup::Korean => "korean",
    }
}

/// Replace the font in a sparse attribute set (only where the family is set); `effective` is the
/// font style the set resolves to (None when it takes the style from elsewhere, so it matches no
/// given style). True when it changed.
fn swap(a: &mut CharAttrs, effective: Option<&str>, family: &str, style: Option<&str>, to_family: &str, to_style: Option<&str>) -> bool {
    let fam_ok = a.font_family.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(family));
    let style_ok = style.is_none_or(|s| effective.is_some_and(|e| e.eq_ignore_ascii_case(s)));
    if !fam_ok || !style_ok {
        return false;
    }
    a.font_family = Some(to_family.to_string());
    if let Some(ts) = to_style {
        a.font_style = Some(ts.to_string());
    }
    true
}

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let family = str_param(p, "family").ok_or_else(|| bad("font.replace", "missing family"))?.to_string();
    let style = str_param(p, "style").map(str::to_string);
    let to_family = str_param(p, "toFamily").ok_or_else(|| bad("font.replace", "missing toFamily"))?.to_string();
    let to_style = str_param(p, "toStyle").map(str::to_string);
    let db = designcraft_fonts::FontDb::global().scoped(s.doc()?.doc.font_scope);
    if family.trim().is_empty() || to_family.trim().is_empty() || !db.has_family(&to_family) {
        return Err(bad("font.replace", "Choose an available replacement font family"));
    }
    if let Some(style) = &to_style
        && !db.has_style(&to_family, style)
    {
        return Err(bad("font.replace", "Choose an available replacement font style"));
    }
    let resolved = db.face(&to_family, to_style.as_deref().or(style.as_deref()).unwrap_or("Regular"));
    if resolved.is_placeholder() {
        return Err(bad("font.replace", "A placeholder font cannot replace document text"));
    }
    let to_family = resolved.family.clone();
    let to_style = (to_style.is_some() || style.is_some()).then(|| resolved.style.clone());
    let styles_too = p.get("redefineStyles").and_then(Value::as_bool).unwrap_or(true);
    s.edit(|d, _| {
        let mut changed = 0usize;
        // Resolve text against the original styles before redefining them. Font family and
        // style can be inherited independently through paragraph and character formatting.
        let original_styles = d.styles.clone();
        let ids: Vec<_> = d.stories.keys().copied().collect();
        for sid in ids {
            let Some(st) = d.story_mut(sid) else { continue };
            let mut pending = vec![st];
            while let Some(st) = pending.pop() {
                let mut ranges = Vec::new();
                for (pi, paragraph) in st.para_ranges().iter().enumerate() {
                    let Some(format) = st.paras.get(pi) else { continue };
                    let (_, base) = original_styles.resolve_para(format);
                    for (run, format) in st.runs() {
                        let start = run.start.max(paragraph.start);
                        // An empty paragraph still uses its paragraph-break character's font.
                        let end = if paragraph.is_empty() && run.contains(&paragraph.start) {
                            st.text.get(start..).and_then(|tail| tail.chars().next()).map_or(start, |c| start.saturating_add(c.len_utf8()))
                        } else {
                            run.end.min(paragraph.end)
                        };
                        if start >= end {
                            continue;
                        }
                        let effective = original_styles.resolve_char(&base, format);
                        if effective.font_family.eq_ignore_ascii_case(&family)
                            && style.as_ref().is_none_or(|s| effective.font_style.eq_ignore_ascii_case(s))
                        {
                            ranges.push((start..end, db.face(&to_family, to_style.as_deref().unwrap_or(&effective.font_style)).style.clone()));
                        }
                    }
                }
                for (range, replacement_style) in ranges {
                    st.format_chars(range, |format| {
                        format.over.font_family = Some(to_family.clone());
                        format.over.font_style = Some(replacement_style.clone());
                    });
                    changed += 1;
                }
                pending.extend(st.tables.values_mut().flat_map(|t| Arc::make_mut(t).cells.iter_mut().map(|c| &mut c.text)));
                pending.extend(st.notes.iter_mut().chain(&mut st.endnotes).map(|n| &mut Arc::make_mut(n).text));
            }
        }
        if styles_too {
            let st = d.styles_mut();
            for ps in &mut st.paragraph {
                let effective = para_font_style(&original_styles, &ps.name);
                changed += swap(&mut ps.chars, Some(&effective), &family, style.as_deref(), &to_family, to_style.as_deref()) as usize;
            }
            for cs in &mut st.character {
                let effective = char_font_style(&original_styles, &cs.name);
                changed += swap(&mut cs.chars, effective.as_deref(), &family, style.as_deref(), &to_family, to_style.as_deref()) as usize;
            }
            for f in &mut st.composite_fonts {
                for e in &mut f.entries {
                    if e.family.eq_ignore_ascii_case(&family) && style.as_ref().is_none_or(|s| e.style.eq_ignore_ascii_case(s)) {
                        e.family.clone_from(&to_family);
                        e.style = db.face(&to_family, to_style.as_deref().unwrap_or(&e.style)).style.clone();
                        changed += 1;
                    }
                }
            }
        }
        Ok(json!({"changed": changed}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_fonts_recomposes_open_documents_without_editing_them() {
        let mut s = Session::new();
        let r = s.execute("font.reload", &json!({})).unwrap();
        assert!(r["cataloged"].is_u64() && r["changed"].is_array(), "{r}");
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Some text here."})).unwrap();
        let (revision, undo) = (s.doc().unwrap().revision, s.doc().unwrap().history.undo.len());
        let cache = Arc::clone(&s.cache);
        s.execute("font.reload", &json!({})).unwrap();
        assert!(!Arc::ptr_eq(&cache, &s.cache), "the layout composed with the old fonts is let go");
        let st = s.doc().unwrap();
        assert_ne!(st.revision, revision, "the canvas draws the document again");
        assert_eq!(st.history.undo.len(), undo, "reloading fonts isn't an edit");
    }

    #[test]
    fn replacement_resolves_inherited_family_and_style_and_rejects_missing_targets() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [0,0,200,200], "content":"text", "text":"Inherited\n\nEnd"})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let sid = *d.stories.keys().next().unwrap();
        let story = d.story_mut(sid).unwrap();
        for para in &mut story.paras {
            para.chars.font_family = Some("Unavailable Family".into());
        }
        let before = s.execute("font.list", &json!({})).unwrap();
        let style = before[0]["style"].clone();
        assert!(s.execute("font.replace", &json!({"family":"Unavailable Family", "toFamily":"Also Missing"})).is_err());
        assert_eq!(before, s.execute("font.list", &json!({})).unwrap());
        s.execute("font.replace", &json!({"family":"Unavailable Family", "style":style, "toFamily":"Source Sans 3", "toStyle":"Regular"})).unwrap();
        assert!(s.execute("font.list", &json!({})).unwrap().as_array().unwrap().iter().all(|f| f["missing"] == false));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(before, s.execute("font.list", &json!({})).unwrap());
    }

    /// `font.list` reports each face's OS/2 fsType and what its bits allow, so a caller can
    /// refuse a face whose licence doesn't allow the export it is about to make.
    #[test]
    fn font_list_reports_the_embedding_licence_bits() {
        use designcraft_fonts::testing::{font_with, with_fs_type, with_table_len};
        const FAMILY: &str = "DocFont List FsType";
        const FS_TYPES: [u16; 3] = [0x0002, 0x0108, 0x0204];
        for fs_type in FS_TYPES {
            designcraft_fonts::FontDb::global()
                .add_font(with_fs_type(font_with(&format!("{FAMILY} {fs_type:04x}"), &['W']).unwrap(), fs_type).unwrap());
        }
        // An OS/2 table cut to nothing can't be read: as if the font had none.
        designcraft_fonts::FontDb::global().add_font(with_table_len(font_with(&format!("{FAMILY} no OS/2"), &['W']).unwrap(), b"OS/2", 0).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // "W W W W Plain Gone": each W in one of the fonts above, Plain in the default (bundled)
        // font, Gone in a family that isn't available.
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "W W W W Plain Gone"})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        let set = |s: &mut Session, at: usize, end: usize, family: &str| {
            s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": end})).unwrap();
            s.execute("type.char", &json!({"fontFamily": family, "fontStyle": "Regular"})).unwrap();
        };
        for (i, fs_type) in FS_TYPES.into_iter().enumerate() {
            set(&mut s, i * 2, i * 2 + 1, &format!("{FAMILY} {fs_type:04x}"));
        }
        set(&mut s, 6, 7, &format!("{FAMILY} no OS/2"));
        set(&mut s, 14, 18, "Nonexistent Sans");
        let l = s.execute("font.list", &json!({})).unwrap();
        let rows = l.as_array().unwrap();
        let entry = |family: &str| rows.iter().find(|f| f["family"] == family).unwrap_or_else(|| panic!("{family}: {l}"));
        let bits = |e: &Value| ["fsType", "restrictedLicence", "bitmapOnly", "noSubsetting", "editable", "previewPrint"].map(|k| e[k].clone());
        let (t, f) = (json!(true), json!(false));
        assert_eq!(entry(&format!("{FAMILY} 0002"))["source"], "added", "{l}");
        assert_eq!(bits(entry(&format!("{FAMILY} 0002"))), [json!(0x0002), t.clone(), f.clone(), f.clone(), f.clone(), f.clone()], "{l}");
        assert_eq!(bits(entry(&format!("{FAMILY} 0108"))), [json!(0x0108), f.clone(), f.clone(), t.clone(), t.clone(), f.clone()], "{l}");
        assert_eq!(bits(entry(&format!("{FAMILY} 0204"))), [json!(0x0204), f.clone(), t.clone(), f.clone(), f.clone(), t.clone()], "{l}");
        // The bundled fonts are OFL: installable embedding, every bit clear.
        let bundled = rows.iter().find(|r| r["source"] == "bundled").unwrap_or_else(|| panic!("no bundled face: {l}"));
        assert_eq!(bits(bundled), [json!(0), f.clone(), f.clone(), f.clone(), f.clone(), f], "{l}");
        // A face without an OS/2 table doesn't say what its licence allows.
        assert_eq!(entry(&format!("{FAMILY} no OS/2"))["missing"], false, "{l}");
        assert_eq!(bits(entry(&format!("{FAMILY} no OS/2"))), [(); 6].map(|()| Value::Null), "{l}");
        // A missing face has no file to read.
        let missing = entry("Nonexistent Sans");
        assert_eq!(missing["missing"], true, "{l}");
        assert_eq!(bits(missing), [(); 6].map(|()| Value::Null), "{l}");
    }

    #[test]
    fn find_and_replace_font() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Some text here."})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "Nonexistent Sans", "fontStyle": "Bold"})).unwrap();
        let l = s.execute("font.list", &json!({})).unwrap();
        assert_eq!(l[0]["family"], "Nonexistent Sans", "missing fonts first: {l}");
        assert_eq!(l[0]["missing"], true);
        assert_eq!(l[0]["characters"], 4);
        // Replace it with an available family.
        let avail = l.as_array().unwrap().iter().find(|f| f["missing"] == false).unwrap()["family"].as_str().unwrap().to_string();
        let r = s.execute("font.replace", &json!({"family": "Nonexistent Sans", "toFamily": avail, "toStyle": "Regular"})).unwrap();
        assert_eq!(r["changed"], 1);
        let l = s.execute("font.list", &json!({})).unwrap();
        assert!(l.as_array().unwrap().iter().all(|f| f["missing"] == false), "{l}");
        // Style definitions are redefined too.
        s.execute("style.paragraph.create", &json!({"name": "Odd", "chars": {"fontFamily": "Nonexistent Sans"}})).unwrap();
        let r = s.execute("font.replace", &json!({"family": "Nonexistent Sans", "toFamily": avail})).unwrap();
        assert_eq!(r["changed"], 1);
        assert_eq!(s.doc().unwrap().doc.styles.para("Odd").unwrap().chars.font_family.as_deref(), Some(avail.as_str()));
    }

    /// InDesign names a family installed in several formats `Family (OTF)`; the plain family
    /// stands for it, and a family that isn't available under either name is still missing.
    #[test]
    fn a_family_with_a_format_suffix_uses_the_plain_family() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Some text here."})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 15})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "Source Serif 4 (OTF)", "fontStyle": "Bold"})).unwrap();
        let l = s.execute("font.list", &json!({})).unwrap();
        let entry = l.as_array().unwrap().iter().find(|f| f["family"] == "Source Serif 4 (OTF)").unwrap();
        assert_eq!((&entry["missing"], &entry["styleMissing"], &entry["source"]), (&json!(false), &json!(false), &json!("bundled")), "{l}");
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, sid, None);
        let faces: Vec<_> =
            cs.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).filter(|g| g.visible && g.len > 0).map(|g| g.face.get()).collect();
        assert!(!faces.is_empty() && faces.iter().all(|f| f.family == "Source Serif 4" && f.style == "Bold"));
        let kinds = |s: &mut Session| {
            s.execute("preflight.run", &json!({})).unwrap()["issues"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["kind"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert!(!kinds(&mut s).iter().any(|k| k == "missingFont"));

        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "Nope (OTF)"})).unwrap();
        let l = s.execute("font.list", &json!({})).unwrap();
        assert_eq!((&l[0]["family"], &l[0]["missing"]), (&json!("Nope (OTF)"), &json!(true)), "{l}");
        assert!(kinds(&mut s).iter().any(|k| k == "missingFont"));
    }

    /// A style name that differs only in spacing (Montilla Design's file sets `Regular ` with a
    /// trailing space) is the face the text is drawn in, not a missing style.
    #[test]
    fn a_style_with_extra_spacing_is_not_missing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Text"})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "Source Serif 4", "fontStyle": "Regular "})).unwrap();
        let l = s.execute("font.list", &json!({})).unwrap();
        let entry = l.as_array().unwrap().iter().find(|f| f["style"] == "Regular ").unwrap();
        assert_eq!((&entry["missing"], &entry["styleMissing"]), (&json!(false), &json!(false)), "{l}");
        s.execute("type.char", &json!({"fontFamily": "Source Serif 4", "fontStyle": "Nope"})).unwrap();
        let l = s.execute("font.list", &json!({})).unwrap();
        assert_eq!(l[0]["styleMissing"], json!(true), "{l}");
    }
}

#[cfg(test)]
mod composite_tests {
    use super::*;
    use designcraft_doc::{
        ParaFormat,
        cjk::{CompositeFont, CompositeFontEntry},
    };

    #[test]
    fn inventory_resolves_composites_in_nested_cell_notes() {
        use designcraft_doc::{StoryId, Table, build::NewDocument};
        let mut d = Document::new(&NewDocument::default());
        d.styles_mut().composite_fonts.push(CompositeFont {
            name: "Mixed".into(),
            entries: vec![
                CompositeFontEntry { family: "Source Serif 4".into(), ..Default::default() },
                CompositeFontEntry { characters: "1".into(), family: "Source Sans 3".into(), ..Default::default() },
            ],
        });
        let mut story = Story::new(StoryId(d.alloc()));
        let mut table = Table::new(1, 1, 1, 0, 0, 100.0);
        let cell = &mut table.cells[0].text;
        cell.insert_note(0, "1", ParaFormat::default());
        Arc::make_mut(&mut cell.notes[0]).text.format_chars(0..1, |f| f.over.font_family = Some("Mixed".into()));
        story.insert_table(0, table);
        d.stories.insert(story.id, Arc::new(story));
        let fonts = list(&d);
        assert!(fonts.iter().any(|f| f["family"] == "Source Sans 3" && f["characters"] == 1));
        assert!(!fonts.iter().any(|f| f["family"] == "Mixed"));
    }

    #[test]
    fn preflight_and_font_list_follow_used_composite_entries_in_notes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [20,20,400,600], "content":"text", "text":"Body"})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        d.styles_mut().composite_fonts.push(CompositeFont {
            name: "Mixed".into(),
            entries: vec![
                CompositeFontEntry { family: "Source Serif 4".into(), ..Default::default() },
                CompositeFontEntry { characters: "1".into(), family: "Missing Note Digits".into(), ..Default::default() },
                CompositeFontEntry { characters: "2".into(), family: "Unused Missing Digits".into(), ..Default::default() },
            ],
        });
        let sid = *d.stories.keys().next().unwrap();
        let st = d.story_mut(sid).unwrap();
        st.insert_note(4, "A1", ParaFormat::default());
        Arc::make_mut(&mut st.notes[0]).text.format_chars(0..2, |f| f.over.font_family = Some("CompositeFont/Mixed".into()));
        let list = s.execute("font.list", &json!({})).unwrap();
        assert!(list.as_array().unwrap().iter().any(|f| f["family"] == "Missing Note Digits" && f["characters"] == 1));
        assert!(!list.to_string().contains("Unused Missing Digits"));
        let issues = s.execute("preflight.run", &json!({})).unwrap();
        let fonts: Vec<_> = issues["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "missingFont").collect();
        assert_eq!(fonts.len(), 1, "{issues}");
        assert!(fonts[0]["message"].as_str().unwrap().contains("Missing Note Digits"));
        s.execute("font.replace", &json!({"family":"Missing Note Digits", "toFamily":"Source Sans 3", "toStyle":"Regular"})).unwrap();
        let issues = s.execute("preflight.run", &json!({})).unwrap();
        assert!(issues["issues"].as_array().unwrap().iter().all(|i| i["kind"] != "missingFont"));
        assert_eq!(s.doc().unwrap().doc.styles.composite_fonts[0].entries[1].characters, "1");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.styles.composite_fonts[0].entries[1].family, "Missing Note Digits");
    }
}

#[cfg(test)]
mod resolution_tests {
    use super::*;

    #[test]
    fn inventory_distinguishes_missing_styles_and_replacement_chooses_an_available_style() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect":[20,20,300,400],"content":"text","text":"Body"})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let sid = *d.stories.keys().next().unwrap();
        d.story_mut(sid).unwrap().format_chars(0..4, |f| {
            f.over.font_family = Some("Source Sans 3".into());
            f.over.font_style = Some("Unavailable Style".into());
        });
        let before = s.execute("font.list", &json!({})).unwrap();
        assert_eq!(before[0]["matchStatus"], "styleSubstitute");
        assert_eq!(before[0]["missing"], false);
        assert_eq!(before[0]["styleMissing"], true);
        assert_eq!(before[0]["resolvedStyle"], "Regular");
        let preflight = s.execute("preflight.run", &json!({})).unwrap();
        assert!(preflight["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "missingFontStyle"));
        s.execute("font.replace", &json!({"family":"Source Sans 3","toFamily":"Source Serif 4"})).unwrap();
        let after = s.execute("font.list", &json!({})).unwrap();
        assert_eq!(after[0]["matchStatus"], "exact");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(before, s.execute("font.list", &json!({})).unwrap());
    }

    /// #2618: a face's legacy family name with a style it doesn't have (`Source Serif 4
    /// Semibold` `Regular`, which the lookup takes to Source Serif 4 Regular) is a substitute,
    /// not exact; the typographic name and an alternate spelling of it stay exact.
    #[test]
    fn a_legacy_family_name_resolving_to_another_face_is_a_style_substitute() {
        let status = |family: &str, style: &str| {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            s.execute("frame.create", &json!({"rect":[20,20,300,400],"content":"text","text":"Body"})).unwrap();
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let sid = *d.stories.keys().next().unwrap();
            d.story_mut(sid).unwrap().format_chars(0..4, |f| {
                f.over.font_family = Some(family.into());
                f.over.font_style = Some(style.into());
            });
            let list = s.execute("font.list", &json!({})).unwrap();
            let font = list.as_array().unwrap().iter().find(|f| f["family"] == family).cloned().unwrap();
            let preflight = s.execute("preflight.run", &json!({})).unwrap();
            let flagged = preflight["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "missingFontStyle");
            (font, flagged)
        };
        let (font, flagged) = status("Source Serif 4 Semibold", "Regular");
        assert_eq!((font["resolvedFamily"].as_str(), font["resolvedStyle"].as_str()), (Some("Source Serif 4"), Some("Regular")), "{font}");
        assert_eq!(font["matchStatus"], "styleSubstitute", "{font}");
        assert_eq!(font["styleMissing"], true);
        assert_eq!(font["missing"], false);
        assert!(flagged, "preflight reports the substituted style");
        for (family, style) in [("Source Serif 4", "Semibold"), ("Source Serif 4 (OTF)", "Semibold"), ("Source Serif 4", "Regular")] {
            let (font, flagged) = status(family, style);
            assert_eq!(font["matchStatus"], "exact", "{family} {style}: {font}");
            assert!(!flagged, "{family} {style}");
        }
    }
}
