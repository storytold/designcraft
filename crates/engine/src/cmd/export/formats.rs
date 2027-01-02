use super::flatten::{push_omitted_svg_warnings, rasterize_where_with_omitted, threaded_within};
use super::hidden::{with_skipped, without_hidden};
use super::pdf::pages_param;
use super::{Arc, Cow, EngineError, Result, Session, Value, bad, json, str_param};

/// Calls `f` with `st` and every story inside it (table cells and notes, which can hold their
/// own), to the exporters' nesting limit.
fn each_story(st: &mut designcraft_doc::Story, depth: usize, f: &mut impl FnMut(&mut designcraft_doc::Story)) {
    f(st);
    if depth >= 8 {
        return;
    }
    for t in st.tables.values_mut() {
        for c in &mut Arc::make_mut(t).cells {
            each_story(&mut c.text, depth + 1, f);
        }
    }
    for n in &mut st.notes {
        each_story(&mut Arc::make_mut(n).text, depth + 1, f);
    }
    for n in &mut st.endnotes {
        each_story(&mut Arc::make_mut(n).text, depth + 1, f);
    }
}

fn holds_xrefs(st: &designcraft_doc::Story, depth: usize) -> bool {
    !st.xrefs.is_empty()
        || depth < 8
            && (st.tables.values().any(|t| t.cells.iter().any(|c| holds_xrefs(&c.text, depth + 1)))
                || st.notes.iter().any(|n| holds_xrefs(&n.text, depth + 1))
                || st.endnotes.iter().any(|n| holds_xrefs(&n.text, depth + 1)))
}

/// `d` with every cross-reference holding the page its destination is on now: the writers of
/// story text don't compose, so they show the page the reference holds. The pages are read in
/// `source`, the document as laid out (`d` may have text frames rasterized away).
fn with_xref_pages<'a>(
    d: &'a designcraft_doc::Document,
    source: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
) -> Cow<'a, designcraft_doc::Document> {
    let ids: Vec<designcraft_doc::StoryId> = d.stories.iter().filter(|(_, st)| holds_xrefs(st, 0)).map(|(id, _)| *id).collect();
    let mut out = Cow::Borrowed(d);
    if ids.is_empty() {
        return out;
    }
    let index = cache.xref_index(source);
    for id in ids {
        let Some(st) = out.to_mut().story_mut(id) else { continue };
        each_story(st, 0, &mut |st| {
            for x in &mut st.xrefs {
                let live = index.page(x.target);
                // Edited text keeps the page it last showed when the destination is gone.
                if live.is_some() || x.text.is_none() {
                    Arc::make_mut(x).page = live.map(str::to_string);
                }
            }
        });
    }
    out
}

/// The document a story's text export reads: composed for page numbers only when the format
/// writes them (tagged text doesn't) and story `sid` holds a cross-reference.
fn story_export_doc<'a>(
    d: &'a designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    sid: designcraft_doc::StoryId,
    format: &str,
) -> Cow<'a, designcraft_doc::Document> {
    if format != "tagged" && d.stories.get(&sid).is_some_and(|st| holds_xrefs(st, 0)) { with_xref_pages(d, d, cache) } else { Cow::Borrowed(d) }
}

/// HTML and reflowable EPUB read embedded bytes only: every used linked asset gets its output
/// bytes embedded, and EPS its preview. The session's own assets stay as they are.
fn eps_previews(d: &designcraft_doc::Document) -> (Cow<'_, designcraft_doc::Document>, Vec<String>) {
    // Match the exporter's reading order and visible story content (including Article exclusions),
    // not every asset in the document: unused or hidden graphics must not prevent an export.
    let used = designcraft_epub::used_assets(d);
    let mut out = Cow::Borrowed(d);
    let mut warnings = Vec::new();
    for id in used {
        let Some(a) = d.assets.get(&id) else { continue };
        let linked = a.data.is_linked();
        let got = match a.output_bytes() {
            Ok(got) => got,
            Err(e) => {
                if linked {
                    warnings.push(format!("{}: the linked file is unavailable ({e}); graphic omitted", a.name));
                }
                continue;
            }
        };
        let bytes = got.bytes;
        let eps = designcraft_images::is_eps(&bytes);
        // Embedded bytes the writers read as they are; a linked asset's bytes are read here
        // (the writers only see embedded data), and EPS is replaced by its preview.
        if !eps && !linked {
            continue;
        }
        warnings.extend(got.warning);
        let data = if eps {
            let png = designcraft_images::eps_png(&bytes);
            if png.is_none() {
                warnings.push(format!("{}: unusable EPS preview; graphic omitted", a.name));
            }
            png.unwrap_or_default()
        } else {
            bytes.as_ref().clone()
        };
        if let Some(a) = out.to_mut().assets.get_mut(&id) {
            let a = Arc::make_mut(a);
            if eps {
                a.mime = "image/png".into();
            } else if got.proxied
                && let Some(proxy) = &a.proxy
            {
                a.mime = proxy.mime.clone();
            }
            a.data = designcraft_doc::AssetData::embedded(data);
        }
    }
    (out, warnings)
}

pub(super) fn export_html(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let (_, skipped) = without_hidden("file.exportHtml", &st.doc, None)?;
    let opts = designcraft_epub::HtmlOptions {
        title: str_param(p, "title").map(str::to_string),
        language: str_param(p, "language").map(str::to_string),
        generic_families: generic_families(&st.doc),
    };
    let paged = with_xref_pages(&st.doc, &st.doc, &s.cache);
    let (doc, mut warnings) = eps_previews(&paged);
    let text = designcraft_epub::export_html(&doc, &opts);
    warnings.extend(crate::cmd::buttons::export_warnings(&st.doc, designcraft_doc::ExportTarget::Html));
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, text.as_bytes()).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": text.len(), "warnings": warnings}))
        }
        None => Ok(json!({"bytes": text.len(), "text": text, "warnings": warnings})),
    }
    .map(|r| with_skipped(r, skipped))
}

pub(super) fn export_pptx(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.exportPptx";
    let p = &super::settings::page_numbering(s, ID, p)?;
    let st = s.doc()?;
    let line_breaks = match str_param(p, "lineBreaks") {
        None | Some("keep") => designcraft_pptx::LineBreaks::Keep,
        Some("reflow") => designcraft_pptx::LineBreaks::Reflow,
        Some(x) => return Err(bad(ID, format!("unknown lineBreaks `{x}` (keep, reflow)"))),
    };
    let (pages, skipped) = without_hidden(ID, &st.doc, pages_param(ID, p, st.doc.page_count())?)?;
    let opts = designcraft_pptx::PptxOptions {
        pages,
        line_breaks,
        title: str_param(p, "title").map(str::to_string),
        author: str_param(p, "author").map(str::to_string),
        created: None,
        embed_fonts: p.get("embedFonts").and_then(Value::as_bool).unwrap_or(false),
    };
    // Object Export Options › Rasterize, and what PowerPoint has no objects for (a threaded frame,
    // or an object holding one, stays as it is: a picture of it would drop the rest of its story).
    let auto = p.get("rasterize").and_then(Value::as_bool).unwrap_or(true);
    let (raster, rasterized, raster_omitted) = rasterize_where_with_omitted(&st.doc, &s.cache, 300.0, true, |it| {
        !threaded_within(&st.doc, it, 0) && (it.export_options.rasterize || (auto && designcraft_pptx::needs_raster(&st.doc, it)))
    });
    let doc: &designcraft_doc::Document = raster.as_ref().unwrap_or(&st.doc);
    let mut r = designcraft_pptx::export_pptx(doc, &s.cache, &opts).map_err(|e| EngineError::Other(e.to_string()))?;
    let exported_spreads: Vec<usize> = match &opts.pages {
        Some(pages) => pages.iter().filter_map(|p| st.doc.page_loc(*p).map(|(si, _)| si)).collect(),
        None => (0..st.doc.spreads.len()).collect(),
    };
    push_omitted_svg_warnings(&st.doc, &raster_omitted, &exported_spreads, &mut r.warnings);
    if rasterized > 0 {
        r.warnings.push(format!("{rasterized} object(s) went in as images"));
    }
    // A slide has no room for the overset text either (#1465).
    r.warnings.extend(crate::cmd::preflight::overset_warnings(s, opts.pages.as_deref()));
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &r.bytes).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": r.bytes.len(), "slides": r.slides, "warnings": r.warnings}))
        }
        None => Ok(json!({"base64": crate::cmd::file::base64_encode(&r.bytes), "bytes": r.bytes.len(), "slides": r.slides, "warnings": r.warnings})),
    }
    .map(|r| with_skipped(r, skipped))
}

pub(super) fn has_story_target(s: &Session) -> std::result::Result<(), String> {
    crate::cmd::text::story_of(s, &Value::Null).map(|_| ()).ok_or_else(|| "edit text or select a text frame".into())
}

pub(super) fn export_text(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.exportText";
    let sid = crate::cmd::text::validated_story_of(s, p, ID)?.ok_or_else(|| bad(ID, "edit text or select a text frame"))?;
    let source = &s.doc()?.doc;
    let path = str_param(p, "path");
    let format = match str_param(p, "format") {
        Some(f @ ("rtf" | "tagged")) => f,
        Some("txt") | Some("text") => "txt",
        Some(f) => return Err(bad(ID, format!("unknown format `{f}` (txt, rtf, tagged)"))),
        None if path.is_some_and(|x| craft_file_formats::detect(x, &[]) == Some(craft_file_formats::Format::Rtf)) => "rtf",
        None => "txt",
    };
    let paged = story_export_doc(source, &s.cache, sid, format);
    let doc: &designcraft_doc::Document = &paged;
    let story = doc.stories.get(&sid).ok_or_else(|| bad(ID, format!("no story {}", sid.0)))?;
    let text = match format {
        "rtf" => designcraft_textimport::export::rtf(doc, story),
        "tagged" => designcraft_textimport::tagged::tagged_text(doc, story),
        _ => designcraft_textimport::export::plain_text(doc, story),
    };
    match path {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, text.as_bytes()).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": text.len()}))
        }
        None => Ok(json!({"bytes": text.len(), "text": text})),
    }
}

/// Text of the frames on page `abs`, in line order (for fixed-layout pages).
fn page_text(d: &designcraft_doc::Document, cache: &designcraft_compose::Cache, abs: usize) -> String {
    let mut out = String::new();
    for st in d.stories.values() {
        let cs = cache.get(d, st.id, None);
        let spans = d.visible_spans(st);
        for ft in &cs.frames {
            if d.page_of_item(ft.frame) != Some(abs) {
                continue;
            }
            // Pages render printing-only: a hidden or nonprinting frame or group around it, or a top-level item on a hidden or non-printable layer (members draw on its layer), isn't on the rendered page.
            // Inside a multi-state object only the active state is drawn.
            if d.find(ft.frame).is_some_and(|loc| {
                (1..=loc.path.len()).any(|n| {
                    d.item_at(&designcraft_doc::ItemLoc { spread: loc.spread, path: loc.path[..n].to_vec() }).is_some_and(|it| {
                        it.hidden
                            || it.nonprinting
                            || n == 1 && d.layers.iter().any(|l| (!l.visible || !l.printable) && l.id == it.layer)
                            || n < loc.path.len() && !it.states.is_empty() && loc.path[n] != it.active_state
                    })
                })
            }) {
                continue;
            }
            for l in &ft.lines {
                let r = l.range.start.min(st.text.len())..l.range.end.min(st.text.len());
                // The line's text as it shows: hidden conditional text and deletions left out.
                let t: String =
                    designcraft_doc::Document::visible_text(st, &spans, r).chars().filter(|c| !('\u{E000}'..='\u{F8FF}').contains(c)).collect();
                if !t.trim().is_empty() {
                    out.push_str(t.trim_end_matches('\n'));
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// The CSS generic family of each font family the EPUB/HTML stylesheet names, from the fonts'
/// classification (PANOSE, OS/2 class, name), for the `font-family` fallbacks.
fn generic_families(d: &designcraft_doc::Document) -> std::collections::BTreeMap<String, String> {
    use designcraft_fonts::FontClass;
    let db = designcraft_fonts::FontDb::global().scoped(d.font_scope);
    let mut out = std::collections::BTreeMap::new();
    for (family, _) in designcraft_epub::stylesheet_fonts(d) {
        if out.contains_key(&family) {
            continue;
        }
        let generic = match db.family_kind(&family).map(|(k, _)| k.class) {
            Some(FontClass::Serif | FontClass::SlabSerif) => "serif",
            Some(FontClass::SansSerif) => "sans-serif",
            Some(FontClass::Monospaced) => "monospace",
            Some(FontClass::Script) => "cursive",
            Some(FontClass::Decorative) => "fantasy",
            Some(FontClass::Symbol | FontClass::Other) | None => continue,
        };
        out.insert(family, generic.to_string());
    }
    out
}

/// The faces the EPUB stylesheet names, to package with it; `warnings` gets the ones left out
/// (not available, a licence that forbids embedding, or part of a font collection).
fn embedded_fonts(d: &designcraft_doc::Document, warnings: &mut Vec<String>) -> Vec<designcraft_epub::EmbeddedFont> {
    let db = designcraft_fonts::FontDb::global().scoped(d.font_scope);
    let mut out = Vec::new();
    for (family, style) in designcraft_epub::stylesheet_fonts(d) {
        let face = db.face(&family, &style);
        if !face.family.eq_ignore_ascii_case(&family) {
            warnings.push(format!("font `{family} {style}` is not available; not embedded"));
        } else if face.restricted_licence() || face.bitmap_only() {
            warnings.push(format!("font `{family} {style}`: its licence doesn't allow embedding; not embedded"));
        } else if face.data().starts_with(b"ttcf") {
            warnings.push(format!("font `{family} {style}` is part of a font collection; not embedded"));
        } else {
            out.push(designcraft_epub::EmbeddedFont { family, style: face.style.clone(), data: face.data().to_vec() });
        }
    }
    out
}

/// A Split Document setting (`"off"`, `"exportTags"` or `{"style": name}`), naming a paragraph
/// style the document has.
pub(crate) fn epub_split_param(id: &str, doc: &designcraft_doc::Document, v: &Value) -> Result<designcraft_doc::EpubSplit> {
    let split: designcraft_doc::EpubSplit =
        serde_json::from_value(v.clone()).map_err(|_| bad(id, "`split`: \"off\", \"exportTags\" or {\"style\": name}"))?;
    if let designcraft_doc::EpubSplit::Style(name) = &split
        && doc.styles.para(name).is_none()
    {
        return Err(bad(id, format!("no paragraph style `{name}`")));
    }
    Ok(split)
}

pub(super) fn export_epub(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let (_, skipped) = without_hidden("file.exportEpub", &st.doc, None)?;
    let (shown, _) = st.doc.visible_pages(None);
    let split = p.get("split").map(|v| epub_split_param("file.exportEpub", &st.doc, v)).transpose()?;
    // Object Export Options › Rasterize: those objects go in as images.
    let (raster, _, raster_omitted) =
        rasterize_where_with_omitted(&st.doc, &s.cache, 144.0, false, |it| it.export_options.rasterize && !threaded_within(&st.doc, it, 0));
    let epub_doc: &designcraft_doc::Document = raster.as_ref().unwrap_or(&st.doc);
    let fixed = p.get("fixedLayout").and_then(Value::as_bool).unwrap_or(false);
    let want_cover = p.get("cover").and_then(Value::as_bool).unwrap_or(false);
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = designcraft_render::default_threads();
    let ropts = designcraft_render::RenderOptions { printing_only: true, ..Default::default() };
    let target = if fixed { designcraft_doc::ExportTarget::EpubFixed } else { designcraft_doc::ExportTarget::Epub };
    let mut warnings: Vec<String> = crate::cmd::buttons::export_warnings(&st.doc, target);
    let visible_spreads: Vec<usize> = shown.iter().filter_map(|p| st.doc.page_loc(*p).map(|(si, _)| si)).collect();
    if !fixed {
        push_omitted_svg_warnings(&st.doc, &raster_omitted, &visible_spreads, &mut warnings);
    }
    let first = shown.first().copied().unwrap_or(0);
    // A cover image file (PNG or JPEG), else the first page rendered when `cover` asks for it.
    let cover = match p.get("coverImage").and_then(Value::as_str).filter(|_| !fixed) {
        Some(path) => {
            Some(crate::cmd::datamerge::read_path_capped(path, crate::cmd::datamerge::MAX_IMAGE_FILE_BYTES).map_err(crate::EngineError::Other)?)
        }
        None => (want_cover && !fixed)
            .then(|| {
                let img = rr.render_page(&st.doc, &s.cache, first, 2.0, false, &ropts)?;
                for w in rr.omitted_svg_warnings(&st.doc) {
                    if !warnings.contains(&w) {
                        warnings.push(w);
                    }
                }
                Some(img.to_png())
            })
            .flatten(),
    };
    if let Some(c) = &cover
        && !(c.starts_with(b"\x89PNG") || c.starts_with(&[0xFF, 0xD8, 0xFF]))
    {
        return Err(crate::EngineError::Other("the cover image must be a PNG or JPEG file".into()));
    }
    let opts = designcraft_epub::EpubOptions {
        title: p.get("title").and_then(Value::as_str).map(str::to_string),
        author: p.get("author").and_then(Value::as_str).map(str::to_string),
        language: p.get("language").and_then(Value::as_str).unwrap_or("en").to_string(),
        identifier: p.get("identifier").and_then(Value::as_str).map(str::to_string),
        cover,
        toc_title: p.get("tocTitle").and_then(Value::as_str).map(str::to_string),
        split,
        generic_families: generic_families(&st.doc),
        fonts: if p.get("embedFonts").and_then(Value::as_bool).unwrap_or(false) && !fixed {
            embedded_fonts(&st.doc, &mut warnings)
        } else {
            Vec::new()
        },
        // The export time; on the web the document's own save time stands in.
        #[cfg(not(target_arch = "wasm32"))]
        modified: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()),
        #[cfg(target_arch = "wasm32")]
        modified: None,
    };
    if fixed {
        let d = &st.doc;
        let mut pages = Vec::new();
        for i in shown {
            let Some((si, pi)) = d.page_loc(i) else {
                continue;
            };
            let b = d.spreads[si].pages[pi].bounds();
            let Some(img) = rr.render_page(d, &s.cache, i, 2.0, false, &ropts) else {
                continue;
            };
            for w in rr.omitted_svg_warnings(d) {
                if !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
            pages.push(designcraft_epub::FixedPage { png: img.to_png(), width: b.width(), height: b.height(), text: page_text(d, &s.cache, i) });
        }
        let bytes = designcraft_epub::export_fixed_epub(d, &pages, &opts).map_err(|e| crate::EngineError::Other(e.to_string()))?;
        return match p.get("path").and_then(Value::as_str) {
            Some(path) => {
                write_file(path, &bytes)?;
                Ok(serde_json::json!({"path": path, "bytes": bytes.len(), "pages": pages.len(), "warnings": warnings}))
            }
            None => {
                Ok(serde_json::json!({"base64": crate::cmd::base64_encode(&bytes), "bytes": bytes.len(), "pages": pages.len(), "warnings": warnings}))
            }
        }
        .map(|r| with_skipped(r, skipped));
    }
    let paged = with_xref_pages(epub_doc, &st.doc, &s.cache);
    let (epub_doc, eps_warnings) = eps_previews(&paged);
    warnings.extend(eps_warnings);
    let bytes = designcraft_epub::export_epub(&epub_doc, &opts).map_err(|e| crate::EngineError::Other(e.to_string()))?;
    warnings.extend(
        designcraft_epub::images_without_alt(&epub_doc)
            .into_iter()
            .map(|name| format!("{name}: no alt text (Object Export Options); exported as decorative (alt=\"\")")),
    );
    match p.get("path").and_then(Value::as_str) {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &bytes).map_err(crate::EngineError::Other)?;
            Ok(serde_json::json!({"path": path, "bytes": bytes.len(), "warnings": warnings}))
        }
        None => Ok(serde_json::json!({"base64": crate::cmd::file::base64_encode(&bytes), "bytes": bytes.len(), "warnings": warnings})),
    }
    .map(|r| with_skipped(r, skipped))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    crate::io::write_file(path, bytes).map_err(EngineError::Other)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn write_file(path: &str, _bytes: &[u8]) -> Result<()> {
    Err(EngineError::Other(format!("{path}: no file system on the web; omit `path` to get the bytes")))
}

#[cfg(test)]
mod pptx_tests {
    use serde_json::json;

    use crate::Session;

    fn unzip(b64: &str) -> zip::ZipArchive<std::io::Cursor<Vec<u8>>> {
        zip::ZipArchive::new(std::io::Cursor::new(crate::cmd::file::base64_decode(b64))).unwrap()
    }

    fn read(z: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> String {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut s).unwrap();
        s
    }

    #[test]
    fn sample_exports_editable_slides() {
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        let r = s.execute("file.exportPptx", &json!({})).unwrap();
        assert_eq!(r["slides"], 4);
        let mut z = unzip(r["base64"].as_str().unwrap());
        // The swatch table is a PowerPoint table; the cover picture is embedded; text is text.
        assert!(read(&mut z, "ppt/slides/slide4.xml").contains("<a:tbl>"));
        assert!(read(&mut z, "ppt/slides/slide1.xml").contains("<p:pic>"));
        let text: String = read(&mut z, "ppt/slides/slide2.xml").split("<a:t>").skip(1).filter_map(|t| t.split("</a:t>").next()).collect();
        assert!(text.contains("Notes on the Grid"), "{text}");
        // Fonts are not embedded unless asked (PowerPoint's own default), and the export says so.
        let pres = read(&mut z, "ppt/presentation.xml");
        assert!(!pres.contains("<p:embeddedFontLst>") && !pres.contains("embedTrueTypeFonts=\"1\""), "{pres}");
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("fonts are not embedded")));

        // Asking for embedding is what writes the faces.
        let r = s.execute("file.exportPptx", &json!({"pages": "2-3", "embedFonts": true, "lineBreaks": "reflow"})).unwrap();
        assert_eq!(r["slides"], 2);
        let mut z = unzip(r["base64"].as_str().unwrap());
        let pres = read(&mut z, "ppt/presentation.xml");
        assert!(pres.contains("embedTrueTypeFonts=\"1\"") && pres.contains("<p:embeddedFontLst>"), "{pres}");

        let r = s.execute("file.exportPptx", &json!({"pages": "2-3", "lineBreaks": "reflow"})).unwrap();
        assert_eq!(r["slides"], 2);
        assert!(s.execute("file.exportPptx", &json!({"lineBreaks": "wrap"})).is_err());
        assert!(s.execute("file.exportPptx", &json!({"pages": [9]})).is_err());
    }

    #[test]
    fn cell_diagonal_lines_export_as_cell_diagonal_borders() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        for (row, col, lines) in [(0, 0, "topLeft"), (0, 1, "topRight"), (1, 0, "crossed")] {
            s.execute("table.setCell", &json!({"row": row, "col": col, "diagonal": {"lines": lines, "weight": 3}})).unwrap();
        }
        let r = s.execute("file.exportPptx", &json!({})).unwrap();
        let x = read(&mut unzip(r["base64"].as_str().unwrap()), "ppt/slides/slide1.xml");
        let cells: Vec<&str> = x.split("</a:tc>").filter(|c| c.contains("<a:tcPr")).collect();
        assert_eq!(cells.len(), 4, "{x}");
        let has = |c: &str| (c.contains("<a:lnTlToBr w=\"38100\""), c.contains("<a:lnBlToTr w=\"38100\""));
        let got: Vec<(bool, bool)> = cells.iter().map(|c| has(c)).collect();
        assert_eq!(got, [(true, false), (false, true), (true, true), (false, false)], "{x}");
        // The diagonals follow the four edges and come before the cell's fill, in the schema's order.
        let c = cells[2];
        let at = |tag: &str| c.find(tag).unwrap_or(usize::MAX);
        assert!(at("<a:lnB ") < at("<a:lnTlToBr") && at("<a:lnTlToBr") < at("<a:lnBlToTr"), "{c}");
        assert!(c.rfind("Fill").is_some_and(|f| f > at("<a:lnBlToTr")), "{c}");
        // The slide has no drawing order for them, so diagonals behind the contents are reported.
        let behind = |r: &serde_json::Value| r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("diagonal lines"));
        assert!(!behind(&r), "{}", r["warnings"]);
        s.execute("table.setCell", &json!({"row": 1, "col": 0, "diagonal": {"inFront": false}})).unwrap();
        let r = s.execute("file.exportPptx", &json!({})).unwrap();
        assert!(behind(&r), "{}", r["warnings"]);
    }

    #[test]
    fn rasterize_option_places_a_picture() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200], "shape": "ellipse"})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [r["id"]]})).unwrap();
        let shapes = |s: &mut Session| {
            let r = s.execute("file.exportPptx", &json!({})).unwrap();
            read(&mut unzip(r["base64"].as_str().unwrap()), "ppt/slides/slide1.xml")
        };
        assert!(shapes(&mut s).contains("prst=\"ellipse\""));
        s.execute("object.exportOptions", &json!({"ids": [r["id"]], "rasterize": true})).unwrap();
        let x = shapes(&mut s);
        assert!(x.contains("<p:pic>") && !x.contains("prst=\"ellipse\""), "{x}");
    }

    #[test]
    fn pptx_and_fixed_epub_warn_when_a_placed_svg_omits_nested_svgs() {
        let b64 = |bytes: &[u8]| crate::cmd::file::base64_encode(bytes);
        let clean = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="red"/></svg>"#;
        let broken = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="10" height="10" href="data:image/svg+xml;base64,{}"/></svg>"#,
            b64(b"<svg xmlns='http://www.w3.org/2000/svg'><unclosed")
        );

        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 200, "height": 150})).unwrap();
        let bad_item = s
            .execute("file.place", &json!({"base64": b64(broken.as_bytes()), "name": "nested.svg", "spread": 0, "x": 10, "y": 10, "width": 40}))
            .unwrap();
        s.execute("file.place", &json!({"base64": b64(clean.as_bytes()), "name": "clean.svg", "spread": 1, "x": 10, "y": 10, "width": 40})).unwrap();

        let expected = format!("nested.svg: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING);
        let count_warn =
            |r: &serde_json::Value| r["warnings"].as_array().map_or(0, |w| w.iter().filter(|x| x.as_str() == Some(expected.as_str())).count());

        let p2 = s.execute("file.exportPptx", &json!({"pages": [2]})).unwrap();
        assert_eq!(count_warn(&p2), 0, "clean slide must not warn: {}", p2["warnings"]);

        let p1 = s.execute("file.exportPptx", &json!({"pages": [1]})).unwrap();
        assert_eq!(count_warn(&p1), 1, "PPTX export must warn once: {}", p1["warnings"]);

        let epub = s.execute("file.exportFixedEpub", &json!({})).unwrap();
        assert_eq!(count_warn(&epub), 1, "fixed-layout EPUB export must warn once: {}", epub["warnings"]);

        // Rasterizing the frame through Object Export Options still preserves the warning on page 1 only.
        s.execute("object.exportOptions", &json!({"ids": [bad_item["id"]], "rasterize": true})).unwrap();
        let p1_raster = s.execute("file.exportPptx", &json!({"pages": [1]})).unwrap();
        assert_eq!(count_warn(&p1_raster), 1, "rasterized PPTX frame must still warn: {}", p1_raster["warnings"]);
        let p2_raster = s.execute("file.exportPptx", &json!({"pages": [2]})).unwrap();
        assert_eq!(count_warn(&p2_raster), 0, "unexported rasterized spread must not warn: {}", p2_raster["warnings"]);

        // Flattened PDF export also preserves the warning when transparency rasterizes the placed SVG.
        s.execute("object.opacity", &json!({"ids": [bad_item["id"]], "opacity": 0.5})).unwrap();
        let pdf_flat = s.execute("file.exportPdf", &json!({"pages": [1], "flatten": "low"})).unwrap();
        assert_eq!(count_warn(&pdf_flat), 1, "flattened PDF must warn once: {}", pdf_flat["warnings"]);
        let pdf_p2 = s.execute("file.exportPdf", &json!({"pages": [2], "flatten": "low"})).unwrap();
        assert_eq!(count_warn(&pdf_p2), 0, "unexported flattened spread must not warn: {}", pdf_p2["warnings"]);
    }
}

#[cfg(test)]
mod story_export_tests {
    use super::*;

    /// Composing the document is only paid for when the story's export writes page numbers.
    #[test]
    fn story_export_composes_only_for_its_own_cross_references() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [36, 36, 380, 200], "content": "text", "text": "Anfang"})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [36, 220, 380, 400], "content": "text", "caret": true})).unwrap();
        let [a, b] = [a, b].map(|r| designcraft_doc::StoryId(r["story"].as_u64().unwrap()));
        s.execute("xref.insert", &json!({"paragraph": "Anfang"})).unwrap();
        let doc = &s.doc().unwrap().doc;
        let composes = |sid, format| matches!(story_export_doc(doc, &s.cache, sid, format), Cow::Owned(_));
        assert!(!composes(a, "txt"), "no cross-references");
        assert!(!composes(b, "tagged"), "no page numbers written");
        assert!(composes(b, "txt") && composes(b, "rtf"));
    }
}
