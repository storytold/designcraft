//! Layout → Table of Contents: list the paragraphs of chosen styles with their page names, as a
//! story with "TOC Title" / "TOC Level n" styles (right tab with dot leader) or the entry styles
//! chosen per style. Update Table of Contents regenerates the same story after edits.

use designcraft_compose::{ComposeOptions, caret, compose_story};
use designcraft_doc::{
    Align, Document, NO_CHAR_STYLE, ParaAttrs, ParaFormat, ParagraphStyle, SpreadRef, StoryId, TabAlign, TabStop, Toc, TocEntry, TocPageNumber,
    TocStyle,
};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

/// Register TOC generation and refresh commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "toc.generate",
            "Table of Contents…",
            ["Layout"],
            None,
            "{style?: saved TOC style to start from (the other params override its settings; `entries`/`styles` may then be left out), entries: [{style, level?: 1 (1-9), entryStyle?: paragraph style of its entries (default \"TOC Level n\"), pageNumber?: \"after\"|\"before\"|\"none\", separator?: text between entry and number (default a tab), pageNumberStyle?: character style of the page number, separatorStyle?: character style of the separator, sort?: bool (Sort Entries in Alphabetical Order: among their siblings, each with the entries under it)}] | styles: [names] (levels 1, 2, …), title?: \"Contents\", titleStyle?: paragraph style of the title (default \"TOC Title\"), pageNumbers?: true, createBookmarks?: bool (generate PDF bookmarks; keeps the setting of the style, else of the table it regenerates, when omitted, which is off for a new table), replace?: true (regenerate in place the table of contents made from the same TOC style, or without `style` from no style: the one the selection is in, else the first; false, or no such table, makes a new frame), page?: 1-based page for a new frame (its margins), rect?: [x0,y0,x1,y1] (spread coords)} → {story, entries}",
            has_doc,
            generate
        ),
        cmd!(
            "toc.update",
            "Update Table of Contents",
            ["Layout"],
            None,
            "{} — regenerate the table of contents the selection is in, else every table of contents → {story, entries (of the first), tocs: [{story, entries}]}",
            has_toc,
            |s, _| {
                s.edit(|d, sel| {
                    let which: Vec<usize> = match d.toc_at(sel) {
                        Some(i) => vec![i],
                        None => (0..d.tocs.len()).filter(|&i| d.story(d.tocs[i].story).is_some()).collect(),
                    };
                    let mut done = Vec::new();
                    for i in which {
                        let toc = d.tocs[i].clone();
                        let n = fill(d, &toc, None)?;
                        done.push(json!({"story": toc.story.0, "entries": n}));
                    }
                    let first = done.first().cloned().ok_or_else(|| bad("toc.update", "no table of contents"))?;
                    refresh_bookmarks(d);
                    Ok(json!({"story": first["story"], "entries": first["entries"], "tocs": done}))
                })
            }
        ),
        cmd!(query "toc.entries", "Table of Contents Entries", [], None, "{entries | styles} → [{level, text, page}] without changing the document", has_doc, |s, p| {
            let entries = entries_param(p, "toc.entries")?;
            let d = &s.doc()?.doc;
            let found = sort_entries(collect(d, &entries, &toc_stories(d)), &entries);
            Ok(json!(found.into_iter().map(|e| json!({"level": e.level, "text": e.text, "page": e.page})).collect::<Vec<_>>()))
        }),
        cmd!(
            "toc.style.save",
            "Save TOC Style",
            [],
            None,
            "{name: 1-256 characters (replaces a saved style of that name), entries | styles, title?: \"Contents\", titleStyle?, pageNumbers?: true, createBookmarks?: false} — the settings `toc.generate` takes, saved as a TOC style → {name, styles: count}",
            has_doc,
            save_style
        ),
        cmd!(
            "toc.style.delete",
            "Delete TOC Style",
            [],
            None,
            "{name} — delete a saved TOC style; tables of contents made from it keep their settings and no longer name a style → {name, styles: count}",
            has_doc,
            |s, p| {
                let name = name_param(p, "toc.style.delete")?;
                s.edit(|d, _| {
                    let i =
                        d.toc_styles.iter().position(|t| t.name == name).ok_or_else(|| bad("toc.style.delete", format!("no TOC style `{name}`")))?;
                    d.toc_styles.remove(i);
                    for t in d.tocs.iter_mut().filter(|t| t.style.as_deref() == Some(name.as_str())) {
                        t.style = None;
                    }
                    Ok(json!({"name": name, "styles": d.toc_styles.len()}))
                })
            }
        ),
        cmd!(query "toc.styles", "TOC Styles", [], None, "{} → [{name, title, titleStyle?, entries, pageNumbers, createBookmarks?}] the saved TOC styles", has_doc, |s, _| {
            Ok(json!(s.doc()?.doc.toc_styles))
        }),
    ]
}

fn has_toc(s: &Session) -> std::result::Result<(), String> {
    match s.doc() {
        Ok(st) if st.doc.tocs.iter().any(|t| st.doc.story(t.story).is_some()) => Ok(()),
        _ => Err("the document has no table of contents".into()),
    }
}

/// The stories of every table of contents, which never list their own lines.
fn toc_stories(d: &Document) -> Vec<StoryId> {
    d.tocs.iter().map(|t| t.story).collect()
}

/// The TOC style `name`: trimmed, 1–256 characters.
fn name_param(p: &Value, cmd: &str) -> Result<String> {
    valid_name(p.get("name"), cmd)
}

fn valid_name(v: Option<&Value>, cmd: &str) -> Result<String> {
    let name = v.and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if name.is_empty() {
        return Err(bad(cmd, "a TOC style name is a non-empty string"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("TOC style names are at most {MAX_NAME} characters")));
    }
    if designcraft_doc::reserved_toc_style_name(name) {
        return Err(bad(cmd, format!("`{name}` is the default TOC style's name")));
    }
    Ok(name.to_string())
}

const MAX_ENTRIES: usize = designcraft_doc::MAX_TOC_ENTRIES;
const MAX_NAME: usize = 256;
const MAX_TITLE: usize = 1024;
const MAX_SEPARATOR: usize = 64;
const MAX_STYLES: usize = designcraft_doc::MAX_TOC_STYLES;

fn entries_param(p: &Value, cmd: &str) -> Result<Vec<TocEntry>> {
    let mut entries: Vec<TocEntry> = if let Some(v) = p.get("entries") {
        if v.as_array().is_some_and(|a| a.len() > MAX_ENTRIES) {
            return Err(bad(cmd, format!("at most {MAX_ENTRIES} entries")));
        }
        serde_json::from_value(v.clone()).map_err(|e| bad(cmd, e.to_string()))?
    } else if let Some(a) = p.get("styles").and_then(Value::as_array) {
        if a.len() > MAX_ENTRIES {
            return Err(bad(cmd, format!("at most {MAX_ENTRIES} styles")));
        }
        a.iter().enumerate().filter_map(|(i, v)| v.as_str().map(|s| TocEntry::new(s, (i + 1).min(9) as u8))).collect()
    } else {
        return Err(bad(cmd, "give `entries` or `styles`"));
    };
    for e in &mut entries {
        if !(1..=9).contains(&e.level) {
            return Err(bad(cmd, format!("level {} of `{}` is not 1–9", e.level, e.style)));
        }
        let names = [&e.entry_style, &e.page_number_style, &e.separator_style];
        if e.style.chars().count() > MAX_NAME || names.iter().any(|n| n.as_ref().is_some_and(|n| n.chars().count() > MAX_NAME)) {
            return Err(bad(cmd, format!("style names are at most {MAX_NAME} characters")));
        }
        if let Some(sep) = &mut e.separator {
            if sep.chars().count() > MAX_SEPARATOR {
                return Err(bad(cmd, format!("the separator is at most {MAX_SEPARATOR} characters")));
            }
            *sep = one_line(sep);
        }
        // The defaults are stored as `None`, so a definition reads the same however it was made.
        if e.entry_style.as_deref() == Some("") {
            e.entry_style = None;
        }
        if e.separator.as_deref() == Some("\t") {
            e.separator = None;
        }
        for n in [&mut e.page_number_style, &mut e.separator_style] {
            if n.as_deref().is_some_and(|n| n.is_empty() || n == NO_CHAR_STYLE) {
                *n = None;
            }
        }
    }
    Ok(entries)
}

/// Paragraph breaks in a title or separator would shift the paragraph styles after them.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '\n' | '\r' | '\u{2029}') { ' ' } else { c }).collect()
}

fn para_style_exists(d: &Document, name: &str, cmd: &str) -> Result<()> {
    match d.styles.para(name) {
        Some(_) => Ok(()),
        None => Err(bad(cmd, format!("no paragraph style `{name}`"))),
    }
}

fn char_style_exists(d: &Document, name: &str, cmd: &str) -> Result<()> {
    match d.styles.char_style(name) {
        Some(_) => Ok(()),
        None => Err(bad(cmd, format!("no character style `{name}`"))),
    }
}

/// Sort Entries in Alphabetical Order: the entries of sorted styles change places with each
/// other among their siblings (entries under the same entry of a higher level), each taking the
/// lower-level entries under it along. Other entries keep their places.
fn sort_entries(found: Vec<Found>, entries: &[TocEntry]) -> Vec<Found> {
    if !entries.iter().any(|e| e.sort) {
        return found;
    }
    // Siblings: each entry with the deeper entries that follow it.
    let mut blocks: Vec<Vec<Found>> = Vec::new();
    for f in found {
        match blocks.last_mut() {
            Some(b) if b.first().is_some_and(|head| f.level > head.level) => b.push(f),
            _ => blocks.push(vec![f]),
        }
    }
    // Children first; a child is always deeper than its head, so this stops after nine levels.
    let mut blocks: Vec<Vec<Found>> = blocks
        .into_iter()
        .map(|mut b| {
            let children = b.split_off(1.min(b.len()));
            b.extend(sort_entries(children, entries));
            b
        })
        .collect();
    let sorted = |b: &Vec<Found>| b.first().and_then(|h| entries.get(h.entry)).is_some_and(|e| e.sort);
    let slots: Vec<usize> = (0..blocks.len()).filter(|&i| sorted(&blocks[i])).collect();
    let mut moved: Vec<Vec<Found>> = slots.iter().map(|&i| std::mem::take(&mut blocks[i])).collect();
    let key = |b: &Vec<Found>| b.first().map(|h| (h.text.to_lowercase(), h.text.clone())).unwrap_or_default();
    moved.sort_by_cached_key(key);
    for (i, b) in slots.into_iter().zip(moved) {
        blocks[i] = b;
    }
    blocks.into_iter().flatten().collect()
}

pub struct Found {
    pub level: u8,
    pub text: String,
    pub page: String,
    entry: usize,
    key: (usize, i64, i64),
}

/// Paragraphs in `entries` styles across the document, in page order.
pub fn collect(d: &Document, entries: &[TocEntry], skip: &[StoryId]) -> Vec<Found> {
    let mut out = Vec::new();
    for (sid, st) in &d.stories {
        if skip.contains(sid) || !st.paras.iter().any(|f| entries.iter().any(|e| e.style == f.style)) {
            continue;
        }
        let cs = compose_story(d, *sid, &ComposeOptions::default());
        for (pi, r) in st.para_ranges().into_iter().enumerate() {
            let Some((ei, e)) = entries.iter().enumerate().find(|(_, e)| e.style == st.paras[pi].style) else { continue };
            let text: String = st.text[r.clone()]
                .chars()
                .filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c))
                .map(|c| if c == '\t' || c == '\u{2028}' { ' ' } else { c })
                .collect();
            let text = text.trim().to_string();
            if text.is_empty() {
                continue;
            }
            // Overset paragraphs have no page and are left out (as InDesign does).
            let Some((fi, x, baseline, ..)) = caret(&cs, r.start) else { continue };
            let Some(ft) = cs.frames.get(fi) else { continue };
            if r.start >= ft.range.end && r.start != ft.range.start {
                continue;
            }
            let Some(loc) = d.find(ft.frame) else { continue };
            let SpreadRef::Doc(si) = loc.spread else { continue };
            let Some(item) = d.item(ft.frame) else { continue };
            let b = item.bounds();
            let in_spread = d.spreads[si].page_at_x(b.center().x).unwrap_or(0);
            let abs = d.first_page_of_spread(si) + in_spread;
            out.push(Found {
                level: e.level,
                text,
                entry: ei,
                page: d.page_name(abs),
                key: (abs, ((b.y0 + baseline) * 10.0) as i64, ((b.x0 + x) * 10.0) as i64),
            });
        }
    }
    out.sort_by_key(|f| f.key);
    out
}

fn ensure_styles(d: &mut Document, levels: u8, width: f64) {
    let mut want = vec![("TOC Title".to_string(), ParaAttrs { space_after: Some(12.0), ..Default::default() }, Some(16.0))];
    for l in 1..=levels.max(1) {
        let indent = (l as f64 - 1.0) * 12.0;
        want.push((
            format!("TOC Level {l}"),
            ParaAttrs {
                left_indent: Some(indent),
                space_before: Some(if l == 1 { 4.0 } else { 0.0 }),
                align: Some(Align::Left),
                tabs: Some(vec![TabStop { position: width.max(36.0), align: TabAlign::Right, leader: ". ".into(), align_on: String::new() }]),
                ..Default::default()
            },
            None,
        ));
    }
    let missing: Vec<_> = want.into_iter().filter(|(n, ..)| d.styles.para(n).is_none()).collect();
    if missing.is_empty() {
        return;
    }
    let st = d.styles_mut();
    for (name, para, size) in missing {
        let chars = designcraft_doc::CharAttrs { size, ..Default::default() };
        st.paragraph.push(ParagraphStyle {
            name,
            based_on: Some(designcraft_doc::story::BASIC_PARAGRAPH.into()),
            next_style: None,
            para,
            chars,
            shortcut: String::new(),
        });
    }
}

/// Rewrite the TOC story; returns the number of entries.
fn fill(d: &mut Document, toc: &Toc, width: Option<f64>) -> Result<usize> {
    let found = collect(d, &toc.entries, &toc_stories(d));
    let levels = toc.entries.iter().map(|e| e.level).max().unwrap_or(1);
    let width = width.unwrap_or_else(|| {
        d.story(toc.story).and_then(|st| st.frames.first()).and_then(|f| d.item(*f)).map(|i| i.text_area().width()).unwrap_or(300.0)
    });
    ensure_styles(d, levels, width);
    for name in toc.entries.iter().filter_map(|e| e.entry_style.as_deref()).chain(toc.title_style.as_deref()) {
        para_style_exists(d, name, "toc.generate")?;
    }
    for name in toc.entries.iter().flat_map(|e| [e.page_number_style.as_deref(), e.separator_style.as_deref()]).flatten() {
        char_style_exists(d, name, "toc.generate")?;
    }
    let found = sort_entries(found, &toc.entries);
    let mut text = String::new();
    let mut styles = Vec::new();
    // Character styles of page numbers and separators: (byte range, style).
    let mut spans: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    if !toc.title.is_empty() {
        text.push_str(&toc.title);
        styles.push(toc.title_style.clone().unwrap_or_else(|| "TOC Title".into()));
    }
    for f in &found {
        let Some(e) = toc.entries.get(f.entry) else { continue };
        if !text.is_empty() {
            text.push('\n');
        }
        let sep = e.separator.as_deref().unwrap_or("\t");
        let mut push = |text: &mut String, s: &str, style: Option<&str>| {
            let start = text.len();
            text.push_str(s);
            if let Some(style) = style {
                spans.push((start..text.len(), style.to_string()));
            }
        };
        let (number, between) = (e.page_number_style.as_deref(), e.separator_style.as_deref());
        match e.page_number {
            TocPageNumber::After if toc.page_numbers => {
                text.push_str(&f.text);
                push(&mut text, sep, between);
                push(&mut text, &f.page, number);
            }
            TocPageNumber::Before if toc.page_numbers => {
                push(&mut text, &f.page, number);
                push(&mut text, sep, between);
                text.push_str(&f.text);
            }
            _ => text.push_str(&f.text),
        }
        styles.push(e.entry_style.clone().unwrap_or_else(|| format!("TOC Level {}", f.level.max(1))));
    }
    {
        let st = d.story_mut(toc.story).ok_or(designcraft_doc::DocError::NoStory(toc.story))?;
        let len = st.len();
        st.replace(0..len, &text);
        // The text takes the format of the old first character: its character style would spread
        // over the whole table (a page number before the first entry, without a title).
        st.format_chars(0..st.len(), |f| f.style = NO_CHAR_STYLE.into());
        for (r, style) in spans {
            st.format_chars(r, |f| f.style.clone_from(&style));
        }
        for (pi, r) in st.para_ranges().into_iter().enumerate() {
            if let Some(name) = styles.get(pi) {
                st.format_paras(r.start..r.start, |f| *f = ParaFormat { style: name.clone(), ..Default::default() });
            }
        }
    }
    d.prune_story_text_ranges(toc.story);
    Ok(found.len())
}

/// Replace the generated PDF bookmarks with those of every table of contents that creates them,
/// in the order of `Document::tocs`, where the first generated bookmark was.
fn refresh_bookmarks(d: &mut Document) {
    let skip = toc_stories(d);
    let made: Vec<_> = d
        .tocs
        .iter()
        .filter(|t| t.create_bookmarks && d.story(t.story).is_some())
        .flat_map(|t| bookmarks(&sort_entries(collect(d, &t.entries, &skip), &t.entries)))
        .collect();
    let insertion = d.bookmarks.iter().position(|b| b.generated_by_toc).unwrap_or(d.bookmarks.len());
    d.bookmarks.retain(|b| !b.generated_by_toc);
    d.bookmarks.splice(insertion..insertion, made);
}

/// Levels are validated to 1–9. Recursion follows strictly increasing levels, including when
/// a document skips a level; each destination is the physical page, not its section label.
fn bookmarks(found: &[Found]) -> Vec<designcraft_doc::Bookmark> {
    /// Collect descendants until the next sibling or ancestor entry.
    fn children(iter: &mut std::iter::Peekable<std::slice::Iter<'_, Found>>, parent: u8) -> Vec<designcraft_doc::Bookmark> {
        let mut out = Vec::new();
        while iter.peek().is_some_and(|f| f.level > parent) {
            let Some(f) = iter.next() else { break };
            out.push(designcraft_doc::Bookmark { name: f.text.clone(), page: f.key.0, children: children(iter, f.level), generated_by_toc: true });
        }
        out
    }
    children(&mut found.iter().peekable(), 0)
}

/// The TOC settings in `p` over those of `base` (a saved TOC style), validated. The name is
/// left empty.
fn settings_param(p: &Value, base: Option<&TocStyle>, cmd: &str) -> Result<TocStyle> {
    let entries = match base {
        Some(b) if p.get("entries").is_none() && p.get("styles").is_none() => b.entries.clone(),
        _ => entries_param(p, cmd)?,
    };
    if entries.is_empty() {
        return Err(bad(cmd, "no entries"));
    }
    let title = str_param(p, "title").or(base.map(|b| b.title.as_str())).unwrap_or("Contents");
    if title.chars().count() > MAX_TITLE {
        return Err(bad(cmd, format!("the title is at most {MAX_TITLE} characters")));
    }
    let title_style = match p.get("titleStyle") {
        Some(_) => str_param(p, "titleStyle").filter(|n| !n.is_empty()).map(str::to_string),
        None => base.and_then(|b| b.title_style.clone()),
    };
    if title_style.as_ref().is_some_and(|n| n.chars().count() > MAX_NAME) {
        return Err(bad(cmd, format!("style names are at most {MAX_NAME} characters")));
    }
    let page_numbers = p.get("pageNumbers").and_then(Value::as_bool).or(base.map(|b| b.page_numbers)).unwrap_or(true);
    let create_bookmarks = match p.get("createBookmarks") {
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "createBookmarks must be a boolean"))?,
        None => base.is_some_and(|b| b.create_bookmarks),
    };
    Ok(TocStyle { name: String::new(), title: one_line(title), title_style, entries, page_numbers, create_bookmarks })
}

/// Every paragraph and character style the settings name exists.
fn styles_exist(d: &Document, t: &TocStyle, cmd: &str) -> Result<()> {
    let entries = t.entries.iter().map(|e| e.style.as_str());
    for name in entries.chain(t.entries.iter().filter_map(|e| e.entry_style.as_deref())).chain(t.title_style.as_deref()) {
        para_style_exists(d, name, cmd)?;
    }
    for name in t.entries.iter().flat_map(|e| [e.page_number_style.as_deref(), e.separator_style.as_deref()]).flatten() {
        char_style_exists(d, name, cmd)?;
    }
    Ok(())
}

/// Validate the settings and save them as a TOC style, replacing one of the same name.
fn save_style(s: &mut Session, p: &Value) -> Result<Value> {
    let name = name_param(p, "toc.style.save")?;
    let style = TocStyle { name: name.clone(), ..settings_param(p, None, "toc.style.save")? };
    s.edit(|d, _| {
        styles_exist(d, &style, "toc.style.save")?;
        // The generated styles it falls back to exist from now on, as `toc.generate` makes them.
        let generated = style.entries.iter().filter(|e| e.entry_style.is_none()).map(|e| e.level).max();
        if style.title_style.is_none() || generated.is_some() {
            // No frame exists yet: the tab goes where a new table of contents on the first page puts it, its margins.
            let width = d.page_loc(0).map_or(300.0, |(si, pi)| d.spreads[si].pages[pi].margin_rect().width());
            ensure_styles(d, generated.unwrap_or(1), width);
        }
        match d.toc_styles.iter().position(|t| t.name == name) {
            Some(i) => d.toc_styles[i] = style,
            None if d.toc_styles.len() >= MAX_STYLES => return Err(bad("toc.style.save", format!("at most {MAX_STYLES} TOC styles"))),
            None => d.toc_styles.push(style),
        }
        Ok(json!({"name": name, "styles": d.toc_styles.len()}))
    })
}

/// Validate the TOC settings and generate its frame, text, and outline in one edit.
fn generate(s: &mut Session, p: &Value) -> Result<Value> {
    let style = match p.get("style") {
        None | Some(Value::Null) => None,
        v => Some(valid_name(v, "toc.generate")?),
    };
    let base = match &style {
        Some(name) => {
            let found = s.doc()?.doc.toc_styles.iter().find(|t| &t.name == name).cloned();
            Some(found.ok_or_else(|| bad("toc.generate", format!("no TOC style `{name}`")))?)
        }
        None => None,
    };
    let settings = settings_param(p, base.as_ref(), "toc.generate")?;
    // Omitted, it is the style's setting, else that of the table regenerated.
    let keep_bookmarks = p.get("createBookmarks").is_none() && base.is_none();
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(true);
    let rect = super::rect_param(p, "rect");
    if rect.is_some_and(|r| ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) || r.width() <= 0.0 || r.height() <= 0.0) {
        return Err(bad("toc.generate", "`rect` must be finite with a positive size"));
    }
    let page = p.get("page").and_then(Value::as_u64).map_or(Some(0), |n| usize::try_from(n.max(1) - 1).ok());
    let page = page.ok_or_else(|| bad("toc.generate", "no such page"))?;
    s.edit(|d, sel| {
        for e in &settings.entries {
            para_style_exists(d, &e.style, "toc.generate")?;
        }
        // Tables whose story was deleted can no longer be updated.
        let live: Vec<Toc> = d.tocs.iter().filter(|t| d.story(t.story).is_some()).cloned().collect();
        d.tocs = live;
        // Replace: regenerate in place the table made from the same style, preferring the one at
        // the selection; otherwise make a frame.
        let target =
            if replace { d.toc_at(sel).filter(|&i| d.tocs[i].style == style).or_else(|| d.tocs.iter().position(|t| t.style == style)) } else { None };
        let (story, width) = match target {
            Some(i) => (d.tocs[i].story, None),
            None => {
                let (si, pi) = d.page_loc(page).ok_or_else(|| bad("toc.generate", format!("no page {}", page + 1)))?;
                let r: Rect = rect.unwrap_or_else(|| d.spreads[si].pages[pi].margin_rect());
                let layer = d.default_layer();
                let (fid, sid) = d.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default())?;
                *sel = designcraft_doc::Selection::items(vec![fid]);
                let w = d.item(fid).map(|i| i.text_area().width());
                (sid, w)
            }
        };
        let create_bookmarks = match target {
            Some(i) if keep_bookmarks => d.tocs[i].create_bookmarks,
            _ => settings.create_bookmarks,
        };
        let toc = Toc {
            story,
            style: style.clone(),
            title: settings.title.clone(),
            entries: settings.entries.clone(),
            page_numbers: settings.page_numbers,
            title_style: settings.title_style.clone(),
            create_bookmarks,
        };
        let n = fill(d, &toc, width)?;
        match target {
            Some(i) => d.tocs[i] = toc,
            None => d.tocs.push(toc),
        }
        refresh_bookmarks(d);
        Ok(json!({"story": story.0, "entries": n}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_lists_headings_in_page_order_and_updates() {
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        let r = s.execute("toc.generate", &json!({"styles": ["Headline", "Cover Title"], "page": pages + 1})).unwrap();
        assert!(r["entries"].as_u64().unwrap() >= 2, "{r}");
        let d = &s.doc().unwrap().doc;
        let sid = StoryId(r["story"].as_u64().unwrap());
        let text = d.story(sid).unwrap().text.clone();
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines[0], "Contents");
        // Cover title (page 1) comes before the feature headline (page 2+).
        let cover = lines.iter().position(|l| l.starts_with("The Quiet")).unwrap();
        let head = lines.iter().position(|l| l.starts_with("Notes on the Grid")).unwrap();
        assert!(cover < head);
        assert!(lines[head].ends_with("\t2") || lines[head].contains('\t'), "{}", lines[head]);
        assert_eq!(d.story(sid).unwrap().paras[head].style, "TOC Level 1");
        assert!(d.styles.para("TOC Level 2").is_some());
        // Edit a heading, then update.
        let hid = d.stories.iter().find(|(_, st)| st.text.starts_with("Notes on the Grid")).map(|(id, _)| *id).unwrap();
        s.execute("story.replaceRange", &json!({"story": hid.0, "start": 0, "end": 5, "text": "Thoughts"})).unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        assert!(text.contains("Thoughts on the Grid"), "{text}");
        s.doc().unwrap().doc.check().unwrap();
    }

    fn sample_with_toc_page() -> (Session, usize) {
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        (s, pages + 1)
    }

    fn toc_lines(s: &Session) -> Vec<(String, String)> {
        let d = &s.doc().unwrap().doc;
        let st = d.story(d.tocs[0].story).unwrap();
        st.para_ranges().into_iter().zip(&st.paras).map(|(r, f)| (st.text[r].trim_end_matches('\n').to_string(), f.style.clone())).collect()
    }

    #[test]
    fn toc_entry_style_page_number_position_and_separator_survive_update() {
        let (mut s, page) = sample_with_toc_page();
        let basic = designcraft_doc::story::BASIC_PARAGRAPH;
        s.execute(
            "toc.generate",
            &json!({"page": page, "title": "In This Issue", "titleStyle": basic, "entries": [
                {"style": "Cover Title", "level": 1, "pageNumber": "before", "separator": " — "},
                {"style": "Headline", "level": 2, "entryStyle": basic, "pageNumber": "none"},
            ]}),
        )
        .unwrap();
        let check = |s: &Session, headline: &str| {
            let lines = toc_lines(s);
            assert_eq!(lines[0], ("In This Issue".to_string(), basic.to_string()));
            let cover = lines.iter().find(|(t, _)| t.contains("The Quiet")).unwrap();
            assert!(cover.0.starts_with("1 — The Quiet"), "{cover:?}");
            assert_eq!(cover.1, "TOC Level 1");
            let head = lines.iter().find(|(t, _)| t.contains("on the Grid")).unwrap();
            assert!(head.0.starts_with(headline) && !head.0.contains('\t'), "{head:?}");
            assert_eq!(head.1, basic);
        };
        check(&s, "Notes on the Grid");
        let d = &s.doc().unwrap().doc;
        let hid = d.stories.iter().find(|(_, st)| st.text.starts_with("Notes on the Grid")).map(|(id, _)| *id).unwrap();
        s.execute("story.replaceRange", &json!({"story": hid.0, "start": 0, "end": 5, "text": "Thoughts"})).unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        check(&s, "Thoughts on the Grid");
    }

    #[test]
    fn replace_regenerates_the_toc_in_place_and_off_makes_a_new_frame() {
        let (mut s, page) = sample_with_toc_page();
        let stories = |s: &Session| s.doc().unwrap().doc.stories.len();
        let first = s.execute("toc.generate", &json!({"styles": ["Headline"], "page": page})).unwrap()["story"].clone();
        let n = stories(&s);
        let undo = s.doc().unwrap().history.undo.len();
        let r = s.execute("toc.generate", &json!({"styles": ["Headline"], "title": "Inside", "page": page, "replace": true})).unwrap();
        assert_eq!(r["story"], first);
        assert_eq!(stories(&s), n, "one table of contents");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
        assert_eq!(toc_lines(&s)[0].0, "Inside");
        let r = s.execute("toc.generate", &json!({"styles": ["Headline"], "page": page, "replace": false})).unwrap();
        assert_ne!(r["story"], first);
        assert_eq!(stories(&s), n + 1);
        assert_eq!(s.doc().unwrap().doc.tocs.last().unwrap().story.0, r["story"].as_u64().unwrap());
    }

    #[test]
    fn hostile_toc_params_are_errors_that_leave_the_document_alone() {
        let (mut s, page) = sample_with_toc_page();
        let long = "x".repeat(5000);
        let many: Vec<Value> = (0..65).map(|_| json!({"style": "Headline"})).collect();
        for p in [
            json!({"entries": [{"style": "Headline", "level": 0}]}),
            json!({"entries": [{"style": "Headline", "level": 10}]}),
            json!({"entries": [{"style": "Headline", "level": 300}]}),
            json!({"entries": [{"style": "Headline", "level": -1}]}),
            json!({"entries": [{"style": "Headline", "pageNumber": "sideways"}]}),
            json!({"entries": [{"style": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "entryStyle": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "pageNumberStyle": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "separatorStyle": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "pageNumberStyle": long}]}),
            json!({"entries": [{"style": "Headline", "sort": "yes"}]}),
            json!({"entries": [{"style": "Headline", "separator": long}]}),
            json!({"entries": [{"style": long}]}),
            json!({"entries": many}),
            json!({"entries": "Headline"}),
            json!({"entries": []}),
            json!({"styles": ["Headline"], "titleStyle": "No Such Style"}),
            json!({"styles": ["Headline"], "title": long}),
            json!({"styles": ["Headline"], "rect": [100, 100, 50, 50]}),
            json!({"styles": ["Headline"], "page": u64::MAX}),
            json!([1, 2]),
        ] {
            let rev = s.doc().unwrap().revision;
            assert!(s.execute("toc.generate", &merge(&p, page)).is_err(), "{p}");
            assert_eq!(s.doc().unwrap().revision, rev, "{p}");
            assert!(s.doc().unwrap().doc.tocs.is_empty());
        }
    }

    /// A one-page document whose one story has `paras` (text, paragraph style; the styles are
    /// made here), and an empty second page for the table of contents.
    fn doc_with(paras: &[(&str, &str)]) -> (Session, usize) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut names: Vec<&str> = paras.iter().map(|(_, st)| *st).collect();
        names.dedup();
        for n in names {
            if s.doc().unwrap().doc.styles.para(n).is_none() {
                s.execute("style.paragraph.create", &json!({"name": n})).unwrap();
            }
        }
        let text = paras.iter().map(|(t, _)| *t).collect::<Vec<_>>().join("\n");
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text", "text": text})).unwrap();
        let mut at = 0;
        for (t, st) in paras {
            s.execute("text.select", &json!({"story": r["story"], "anchor": at, "focus": at})).unwrap();
            s.execute("style.paragraph.apply", &json!({"name": st})).unwrap();
            at += t.len() + 1;
        }
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        (s, 2)
    }

    /// The table of contents' character runs as (text, character style), merged by style.
    fn toc_runs(s: &Session) -> Vec<(String, String)> {
        let d = &s.doc().unwrap().doc;
        let st = d.story(d.tocs[0].story).unwrap();
        let mut out: Vec<(String, String)> = Vec::new();
        for (r, f) in st.runs() {
            match out.last_mut() {
                Some(last) if last.1 == f.style => last.0.push_str(&st.text[r]),
                _ => out.push((st.text[r].to_string(), f.style.clone())),
            }
        }
        out
    }

    #[test]
    fn page_number_and_separator_character_styles_are_applied_and_survive_update() {
        let (mut s, page) = doc_with(&[("Apples", "Head"), ("Pears", "Head")]);
        s.execute("style.character.create", &json!({"name": "Number", "chars": {"fontStyle": "Bold"}})).unwrap();
        s.execute("style.character.create", &json!({"name": "Dots", "chars": {"fill": "[Registration]"}})).unwrap();
        let none = designcraft_doc::NO_CHAR_STYLE.to_string();
        s.execute(
            "toc.generate",
            &json!({"page": page, "title": "", "entries": [
                {"style": "Head", "pageNumberStyle": "Number", "separatorStyle": "Dots", "separator": " … "},
            ]}),
        )
        .unwrap();
        let want = |n: &str| -> Vec<(String, String)> {
            vec![
                ("Apples".into(), none.clone()),
                (" … ".into(), "Dots".into()),
                ("1".into(), "Number".into()),
                (format!("\n{n}"), none.clone()),
                (" … ".into(), "Dots".into()),
                ("1".into(), "Number".into()),
            ]
        };
        assert_eq!(toc_runs(&s), want("Pears"));
        let e = &s.doc().unwrap().doc.tocs[0].entries[0];
        assert_eq!((e.page_number_style.as_deref(), e.separator_style.as_deref()), (Some("Number"), Some("Dots")));
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(toc_runs(&s), want("Pears"));

        // Before the entry, without a title: the first character is a styled page number, and
        // regenerating doesn't spread its style over the rest of the story.
        s.execute(
            "toc.generate",
            &json!({"page": page, "title": "", "entries": [{"style": "Head", "pageNumber": "before", "pageNumberStyle": "Number"}]}),
        )
        .unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(
            toc_runs(&s),
            vec![
                ("1".to_string(), "Number".to_string()),
                ("\tApples\n".into(), none.clone()),
                ("1".into(), "Number".into()),
                ("\tPears".into(), none.clone()),
            ]
        );
        // Without styles everything is [None].
        s.execute("toc.generate", &json!({"page": page, "entries": [{"style": "Head"}]})).unwrap();
        assert!(toc_runs(&s).iter().all(|(_, st)| *st == none), "{:?}", toc_runs(&s));
    }

    #[test]
    fn sorted_styles_list_their_entries_alphabetically_and_keep_their_children() {
        let (mut s, page) = doc_with(&[
            ("Zucchini", "Chapter"),
            ("Zest", "Section"),
            ("Bake", "Section"),
            ("apricot", "Chapter"),
            ("Mix", "Section"),
            ("Bread", "Chapter"),
        ]);
        let lines = |s: &Session| toc_lines(s).into_iter().skip(1).map(|(t, _)| t.split('\t').next().unwrap().to_string()).collect::<Vec<_>>();
        // Chapters sorted (case-insensitively), sections stay in page order under their chapter.
        s.execute(
            "toc.generate",
            &json!({"page": page, "entries": [{"style": "Chapter", "level": 1, "sort": true}, {"style": "Section", "level": 2}]}),
        )
        .unwrap();
        assert_eq!(lines(&s), ["apricot", "Mix", "Bread", "Zucchini", "Zest", "Bake"]);
        assert!(s.doc().unwrap().doc.tocs[0].entries[0].sort);
        // Sections sorted within each chapter only.
        s.execute(
            "toc.generate",
            &json!({"page": page, "entries": [{"style": "Chapter", "level": 1}, {"style": "Section", "level": 2, "sort": true}]}),
        )
        .unwrap();
        assert_eq!(lines(&s), ["Zucchini", "Bake", "Zest", "apricot", "Mix", "Bread"]);
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(lines(&s), ["Zucchini", "Bake", "Zest", "apricot", "Mix", "Bread"]);
        // The preview lists them as they will be set.
        let preview = s.execute("toc.entries", &json!({"entries": [{"style": "Chapter", "level": 1, "sort": true}]})).unwrap();
        let texts: Vec<&str> = preview.as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap()).collect();
        assert_eq!(texts, ["apricot", "Bread", "Zucchini"]);
        // Unsorted: page order.
        s.execute("toc.generate", &json!({"page": page, "styles": ["Chapter", "Section"]})).unwrap();
        assert_eq!(lines(&s), ["Zucchini", "Zest", "Bake", "apricot", "Mix", "Bread"]);
    }

    #[test]
    fn renaming_or_deleting_a_character_style_updates_the_toc_definition() {
        let (mut s, page) = doc_with(&[("Apples", "Head")]);
        s.execute("style.character.create", &json!({"name": "Number"})).unwrap();
        s.execute("style.character.create", &json!({"name": "Dots"})).unwrap();
        s.execute("toc.generate", &json!({"page": page, "entries": [{"style": "Head", "pageNumberStyle": "Number", "separatorStyle": "Dots"}]}))
            .unwrap();
        s.execute("style.character.edit", &json!({"name": "Number", "rename": "Folio"})).unwrap();
        s.execute("style.character.delete", &json!({"name": "Dots"})).unwrap();
        let e = s.doc().unwrap().doc.tocs[0].entries[0].clone();
        assert_eq!((e.page_number_style.as_deref(), e.separator_style), (Some("Folio"), None));
        s.execute("toc.update", &json!({})).unwrap();
        assert!(toc_runs(&s).iter().any(|(t, st)| t == "1" && st == "Folio"), "{:?}", toc_runs(&s));
    }

    /// Refresh preserves manual outline positions, nested destinations, storage, and undo.
    #[test]
    fn toc_bookmarks_refresh_nested_page_destinations_and_preserve_manual_bookmarks() {
        let (mut s, page) = doc_with(&[("First", "Head"), ("Child", "Sub"), ("Last", "Head")]);
        s.execute("layout.section", &json!({"page": 1, "style": "lowerRoman", "startNumber": 4})).unwrap();
        s.execute("bookmark.add", &json!({"name": "Manual", "page": page})).unwrap();
        let p = json!({"page": page, "createBookmarks": true, "entries": [
            {"style": "Head", "level": 1}, {"style": "Sub", "level": 3}
        ]});
        s.execute("toc.generate", &p).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.bookmarks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Manual", "First", "Last"]);
        assert_eq!(d.bookmarks[1].page, 0, "physical page, although its label is iv");
        assert_eq!(d.bookmarks[1].children[0].name, "Child");
        assert!(d.bookmarks[1].children[0].generated_by_toc);
        let sid = d.stories.iter().find(|(_, st)| st.text.starts_with("First")).map(|(sid, _)| *sid).unwrap();
        s.execute("bookmark.add", &json!({"name": "Manual after", "page": page})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 5})).unwrap();
        s.execute("text.insert", &json!({"text": "Changed"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks[1].name, "First", "refresh is explicit");
        s.execute("toc.update", &json!({})).unwrap();
        let refreshed = s.doc().unwrap().doc.bookmarks.clone();
        assert_eq!(refreshed.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Manual", "Changed", "Last", "Manual after"]);
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks, refreshed, "updates do not duplicate bookmarks");
        // Native storage retains both the option and ownership; old bookmarks default to manual.
        let stored = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
        let back: Document = serde_json::from_value(stored).unwrap();
        assert!(back.tocs[0].create_bookmarks);
        assert_eq!(back.bookmarks, refreshed);
        let old: designcraft_doc::Bookmark = serde_json::from_value(json!({"name": "Old", "page": 0})).unwrap();
        assert!(!old.generated_by_toc);
        let mut disabled = p;
        disabled["createBookmarks"] = json!(false);
        s.execute("toc.generate", &disabled).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Manual", "Manual after"]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks, refreshed);
    }

    #[test]
    fn toc_entry_options_round_trip_through_the_native_format() {
        let mut e = TocEntry::new("Head", 2);
        e.page_number_style = Some("Number".into());
        e.separator_style = Some("Dots".into());
        e.sort = true;
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!((&v["pageNumberStyle"], &v["separatorStyle"], &v["sort"]), (&json!("Number"), &json!("Dots"), &json!(true)));
        assert_eq!(serde_json::from_value::<TocEntry>(v).unwrap(), e);
        // Files written before these options read with none of them.
        let old: TocEntry = serde_json::from_value(json!({"style": "Head", "level": 1, "pageNumber": "after"})).unwrap();
        assert_eq!(old, TocEntry::new("Head", 1));
        assert!(serde_json::to_value(&old).unwrap().get("sort").is_none());
    }

    #[test]
    fn two_tables_from_two_saved_styles_coexist_and_update_together() {
        let (mut s, page) = doc_with(&[("Apples", "Head"), ("Figure: a pear", "Caption"), ("Pears", "Head")]);
        assert!(s.doc().unwrap().doc.styles.para("TOC Title").is_none());
        s.execute("toc.style.save", &json!({"name": "Contents", "styles": ["Head"]})).unwrap();
        s.execute("toc.style.save", &json!({"name": "Figures", "title": "Figures", "styles": ["Caption"], "pageNumbers": false})).unwrap();
        // Saving makes the generated styles the saved styles refer to, before any table exists.
        let st = &s.doc().unwrap().doc.styles;
        assert!(st.para("TOC Title").is_some() && st.para("TOC Level 1").is_some());
        // Its page-number tab sits at the right margin of the first page, where a new table's frame ends.
        let d = &s.doc().unwrap().doc;
        let (si, pi) = d.page_loc(0).unwrap();
        let tab = st.para("TOC Level 1").and_then(|p| p.para.tabs.as_ref()).and_then(|t| t.first()).map(|t| t.position);
        assert_eq!(tab, Some(d.spreads[si].pages[pi].margin_rect().width()));
        let styles = s.execute("toc.styles", &json!({})).unwrap();
        assert_eq!(styles.as_array().unwrap().len(), 2, "{styles}");
        let contents = s.execute("toc.generate", &json!({"style": "Contents", "page": page})).unwrap()["story"].as_u64().unwrap();
        // Nothing selected: no table made from the style, so a new frame.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let figures = s.execute("toc.generate", &json!({"style": "Figures", "page": page})).unwrap()["story"].as_u64().unwrap();
        assert_ne!(contents, figures, "the second table gets its own frame");
        let text = |s: &Session, sid: u64| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().text.clone();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.tocs.len(), 2);
        assert!(d.tocs.iter().any(|t| t.style.as_deref() == Some("Figures") && !t.page_numbers));
        assert!(text(&s, contents).contains("Pears") && !text(&s, contents).contains("pear\t"));
        assert!(text(&s, figures).starts_with("Figures") && text(&s, figures).contains("Figure: a pear"));
        // Regenerating from a style replaces the table made from it, not the other one.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let again = s.execute("toc.generate", &json!({"style": "Contents", "title": "Inside"})).unwrap()["story"].as_u64().unwrap();
        assert_eq!(again, contents);
        assert!(text(&s, contents).starts_with("Inside"));
        // With the contents selected, generating from the other style still replaces that style's table.
        let frame = s.doc().unwrap().doc.story(StoryId(contents)).unwrap().frames[0];
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        let other = s.execute("toc.generate", &json!({"style": "Figures", "title": "Pictures"})).unwrap()["story"].as_u64().unwrap();
        assert_eq!(other, figures);
        assert!(text(&s, contents).starts_with("Inside") && text(&s, figures).starts_with("Pictures"));
        assert_eq!(s.doc().unwrap().doc.tocs.len(), 2);

        let body = s.doc().unwrap().doc.stories.iter().find(|(_, st)| st.text.starts_with("Apples")).map(|(id, _)| *id).unwrap();
        s.execute("story.replaceRange", &json!({"story": body.0, "start": 0, "end": 6, "text": "Plums"})).unwrap();
        s.execute("story.replaceRange", &json!({"story": body.0, "start": 14, "end": 15, "text": "A"})).unwrap();
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let r = s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(r["tocs"].as_array().unwrap().len(), 2, "{r}");
        assert!(text(&s, contents).contains("Plums"), "{}", text(&s, contents));
        assert!(text(&s, figures).contains("Figure: A pear"), "{}", text(&s, figures));

        // Deleting a style leaves its table working.
        s.execute("toc.style.delete", &json!({"name": "Figures"})).unwrap();
        assert!(s.doc().unwrap().doc.tocs.iter().all(|t| t.style.as_deref() != Some("Figures")));
        s.execute("toc.update", &json!({})).unwrap();
        assert!(text(&s, figures).contains("Figure: A pear"));
        for bad in [json!({"name": ""}), json!({"name": "x".repeat(300)}), json!({"name": "Nope"})] {
            assert!(s.execute("toc.style.delete", &bad).is_err(), "{bad}");
        }
        for name in ["  ", "[default]", "$id/defaulttocstylename"] {
            assert!(s.execute("toc.style.save", &json!({"name": name, "styles": ["Head"]})).is_err(), "{name}");
        }
        assert!(s.execute("toc.style.save", &json!({"name": "Bad", "styles": ["No Such Style"]})).is_err());
        assert!(s.execute("toc.generate", &json!({"style": "Figures"})).is_err(), "a deleted style");
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn a_document_saved_with_one_toc_object_loads_it() {
        let (mut s, page) = doc_with(&[("Apples", "Head")]);
        s.execute("toc.generate", &json!({"page": page, "styles": ["Head"]})).unwrap();
        let mut v = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
        let o = v.as_object_mut().unwrap();
        let tocs = o.remove("tocs").unwrap();
        assert!(o.get("tocStyles").is_none(), "nothing written without saved styles");
        o.insert("toc".into(), tocs[0].clone());
        let old: Document = serde_json::from_value(v).unwrap();
        assert_eq!(old.tocs, s.doc().unwrap().doc.tocs);
    }

    /// `p` with the TOC page added when it is an object and has none.
    fn merge(p: &Value, page: usize) -> Value {
        let mut p = p.clone();
        if let Some(o) = p.as_object_mut() {
            o.entry("page").or_insert(json!(page));
        }
        p
    }
}
