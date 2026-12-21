use super::flatten::{rasterize_where, threaded};
use super::pdf::pages_param;
use super::{Arc, Cow, EngineError, Result, Session, Value, bad, json, str_param};

pub(super) fn print_booklet(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.printBooklet";
    let kind = match str_param(p, "type").unwrap_or("saddleStitch") {
        "saddleStitch" => designcraft_pdf::BookletKind::SaddleStitch,
        "twoUpConsecutive" | "twoUp" => designcraft_pdf::BookletKind::TwoUpConsecutive,
        t => {
            return Err(bad(ID, format!("unknown type `{t}` (saddleStitch, twoUpConsecutive)")));
        }
    };
    let opts = designcraft_pdf::BookletOptions { kind, space_between: p.get("spaceBetween").and_then(Value::as_f64).unwrap_or(0.0), title: None };
    let st = s.doc()?;
    let r = designcraft_pdf::export_booklet(&crate::cmd::interchange::with_pdf_boxes(&st.doc), &s.cache, &opts)
        .map_err(|e| EngineError::Other(e.to_string()))?;
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &r.bytes).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": r.bytes.len(), "sheets": r.pages, "warnings": r.warnings}))
        }
        None => Ok(json!({"base64": crate::cmd::file::base64_encode(&r.bytes), "bytes": r.bytes.len(), "sheets": r.pages, "warnings": r.warnings})),
    }
}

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
/// bytes embedded, EPS gets its preview, and JPEG XL is converted to PNG (EPUB 3 core media type
/// and broad browser support). The session's own assets stay as they are.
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
        let effective_mime = if got.proxied { a.proxy.as_ref().map_or(a.mime.as_str(), |p| p.mime.as_str()) } else { a.mime.as_str() };
        let jxl = !eps && (designcraft_images::is_jxl(&bytes) || effective_mime == "image/jxl");
        // Embedded bytes the writers read as they are; a linked asset's bytes are read here
        // (the writers only see embedded data), and EPS / JPEG XL are converted to PNG.
        if !eps && !jxl && !linked {
            continue;
        }
        warnings.extend(got.warning);
        let data = if eps {
            let png = designcraft_images::eps_png(&bytes);
            if png.is_none() {
                warnings.push(format!("{}: unusable EPS preview; graphic omitted", a.name));
            }
            png.unwrap_or_default()
        } else if jxl {
            let png = designcraft_images::decode_rgba(&bytes)
                .and_then(|rgba| designcraft_images::png_from_rgba(rgba.width(), rgba.height(), rgba.into_raw()));
            if png.is_none() {
                warnings.push(format!("{}: unusable JPEG XL image; graphic omitted", a.name));
            }
            png.unwrap_or_default()
        } else {
            bytes.as_ref().clone()
        };
        if let Some(a) = out.to_mut().assets.get_mut(&id) {
            let a = Arc::make_mut(a);
            if eps || jxl {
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
    let opts = designcraft_epub::HtmlOptions {
        title: str_param(p, "title").map(str::to_string),
        language: str_param(p, "language").map(str::to_string),
        generic_families: generic_families(&st.doc),
    };
    let paged = with_xref_pages(&st.doc, &st.doc, &s.cache);
    let (doc, warnings) = eps_previews(&paged);
    let text = designcraft_epub::export_html(&doc, &opts);
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, text.as_bytes()).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": text.len(), "warnings": warnings}))
        }
        None => Ok(json!({"bytes": text.len(), "text": text, "warnings": warnings})),
    }
}

pub(super) fn export_pptx(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.exportPptx";
    let st = s.doc()?;
    let line_breaks = match str_param(p, "lineBreaks") {
        None | Some("keep") => designcraft_pptx::LineBreaks::Keep,
        Some("reflow") => designcraft_pptx::LineBreaks::Reflow,
        Some(x) => return Err(bad(ID, format!("unknown lineBreaks `{x}` (keep, reflow)"))),
    };
    let opts = designcraft_pptx::PptxOptions {
        pages: pages_param(ID, p, st.doc.page_count())?,
        line_breaks,
        title: str_param(p, "title").map(str::to_string),
        author: str_param(p, "author").map(str::to_string),
        created: None,
        embed_fonts: p.get("embedFonts").and_then(Value::as_bool).unwrap_or(false),
    };
    // Object Export Options › Rasterize, and what PowerPoint has no objects for (a threaded frame
    // stays text: a picture of it would drop the rest of its story).
    let auto = p.get("rasterize").and_then(Value::as_bool).unwrap_or(true);
    let (raster, rasterized) = rasterize_where(&st.doc, &s.cache, 300.0, true, |it| {
        !threaded(&st.doc, it) && (it.export_options.rasterize || (auto && designcraft_pptx::needs_raster(&st.doc, it)))
    });
    let doc: &designcraft_doc::Document = raster.as_ref().unwrap_or(&st.doc);
    let mut r = designcraft_pptx::export_pptx(doc, &s.cache, &opts).map_err(|e| EngineError::Other(e.to_string()))?;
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

pub(super) fn export_jxl(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.exportJxl";
    let st = s.doc()?;
    let d = &st.doc;
    let scale = match p.get("ppi") {
        Some(v) if !v.is_null() => {
            let ppi = v.as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(ID, "`ppi` must be a positive number"))?;
            ppi / 72.0
        }
        _ => match p.get("scale") {
            None | Some(Value::Null) => 2.0,
            Some(v) => v.as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(ID, "`scale` must be a positive number"))?,
        },
    };
    let bleed = p.get("bleed").and_then(Value::as_bool).unwrap_or(false);
    let spreads = p.get("spreads").and_then(Value::as_bool).unwrap_or(false);
    let opts = designcraft_render::RenderOptions { printing_only: true, rich_black: s.prefs.rich_black_output, ..Default::default() };
    let mut r = designcraft_render::Renderer::new();
    let img = if let Some(v) = p.get("spread").filter(|v| !v.is_null()) {
        let si = v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(ID, "`spread` must be a non-negative integer"))?;
        if si >= d.spreads.len() {
            return Err(bad(ID, format!("no spread {si}")));
        }
        r.render_spread(d, &s.cache, si, scale, bleed, &opts).ok_or_else(|| bad(ID, "the spread could not be rendered"))?
    } else {
        let page = match p.get("page") {
            None | Some(Value::Null) => 0usize,
            Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(ID, "`page` must be a non-negative integer"))?,
        };
        if page >= d.page_count() {
            return Err(bad(ID, format!("no page {page}")));
        }
        if spreads {
            let (si, _) = d.page_loc(page).ok_or_else(|| bad(ID, format!("no page {page}")))?;
            r.render_spread(d, &s.cache, si, scale, bleed, &opts).ok_or_else(|| bad(ID, "the spread could not be rendered"))?
        } else {
            r.render_page(d, &s.cache, page, scale, bleed, &opts).ok_or_else(|| bad(ID, "the page could not be rendered"))?
        }
    };
    let bytes = img.to_jxl().map_err(|e| bad(ID, e))?;
    match str_param(p, "path") {
        Some(path) => {
            write_file(path, &bytes)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "width": img.width, "height": img.height}))
        }
        None => Ok(json!({
            "base64": crate::cmd::file::base64_encode(&bytes),
            "bytes": bytes.len(),
            "width": img.width,
            "height": img.height,
        })),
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
    let split = p.get("split").map(|v| epub_split_param("file.exportEpub", &st.doc, v)).transpose()?;
    // Object Export Options › Rasterize: those objects go in as images.
    let (raster, _) = rasterize_where(&st.doc, &s.cache, 144.0, false, |it| it.export_options.rasterize && !threaded(&st.doc, it));
    let epub_doc: &designcraft_doc::Document = raster.as_ref().unwrap_or(&st.doc);
    let fixed = p.get("fixedLayout").and_then(Value::as_bool).unwrap_or(false);
    let want_cover = p.get("cover").and_then(Value::as_bool).unwrap_or(false);
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = designcraft_render::default_threads();
    let ropts = designcraft_render::RenderOptions { printing_only: true, ..Default::default() };
    let mut warnings: Vec<String> = Vec::new();
    // A cover image file (PNG or JPEG), else the first page rendered when `cover` asks for it.
    let cover = match p.get("coverImage").and_then(Value::as_str).filter(|_| !fixed) {
        Some(path) => {
            Some(crate::cmd::datamerge::read_path_capped(path, crate::cmd::datamerge::MAX_IMAGE_FILE_BYTES).map_err(crate::EngineError::Other)?)
        }
        None => (want_cover && !fixed).then(|| rr.render_page(&st.doc, &s.cache, 0, 2.0, false, &ropts).map(|img| img.to_png())).flatten(),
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
        for i in 0..d.page_count() {
            let Some((si, pi)) = d.page_loc(i) else {
                continue;
            };
            let b = d.spreads[si].pages[pi].bounds();
            let Some(img) = rr.render_page(d, &s.cache, i, 2.0, false, &ropts) else {
                continue;
            };
            pages.push(designcraft_epub::FixedPage { png: img.to_png(), width: b.width(), height: b.height(), text: page_text(d, &s.cache, i) });
        }
        let bytes = designcraft_epub::export_fixed_epub(d, &pages, &opts).map_err(|e| crate::EngineError::Other(e.to_string()))?;
        return match p.get("path").and_then(Value::as_str) {
            Some(path) => {
                write_file(path, &bytes)?;
                Ok(serde_json::json!({"path": path, "bytes": bytes.len(), "pages": pages.len()}))
            }
            None => Ok(serde_json::json!({"base64": crate::cmd::base64_encode(&bytes), "bytes": bytes.len(), "pages": pages.len()})),
        };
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
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    crate::io::write_file(path, bytes).map_err(EngineError::Other)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn write_file(path: &str, _bytes: &[u8]) -> Result<()> {
    Err(EngineError::Other(format!("{path}: no file system on the web; omit `path` to get the bytes")))
}

#[cfg(test)]
mod booklet_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn booklet_imposes_pages_in_pairs() {
        use designcraft_pdf::{BookletKind, booklet_pairs};
        assert_eq!(booklet_pairs(8, BookletKind::SaddleStitch), [(Some(7), Some(0)), (Some(1), Some(6)), (Some(5), Some(2)), (Some(3), Some(4))]);
        assert_eq!(booklet_pairs(6, BookletKind::SaddleStitch)[0], (None, Some(0)), "padded with blanks");
        assert_eq!(booklet_pairs(3, BookletKind::TwoUpConsecutive), [(Some(0), Some(1)), (Some(2), None)]);
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let r = s.execute("file.printBooklet", &json!({"spaceBetween": 18})).unwrap();
        assert_eq!(r["sheets"], 2);
        let pdf = String::from_utf8_lossy(&crate::cmd::file::base64_decode(r["base64"].as_str().unwrap())).into_owned();
        let mb = pdf.find("/MediaBox").map(|i| pdf[i..i + 40].to_string()).unwrap_or_default();
        assert!(mb.contains("1242"), "two 612 pt pages and an 18 pt gap: {mb}");
        assert!(s.execute("file.printBooklet", &json!({"type": "perfectBound"})).is_err());
        // Page 1's black box lands on the right half of the first sheet (page 4 is on the left).
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        let r = s.execute("file.printBooklet", &json!({})).unwrap();
        let bytes = crate::cmd::file::base64_decode(r["base64"].as_str().unwrap());
        let px = designcraft_render::decode_pixmap_page(&bytes, 0).expect("rasterised");
        let (w, h) = (px.width() as f64, px.height() as f64);
        let at = |x: f64, y: f64| px.sample((x / 1224.0 * w) as u16, (y / 792.0 * h) as u16);
        let (ink, blank) = (at(612.0 + 200.0, 200.0), at(200.0, 200.0));
        assert!(ink.a > 200 && ink.r < 60, "right half has page 1: {ink:?}");
        assert!(blank.a < 30 || blank.r > 200, "left half (page 4) is empty: {blank:?}");
    }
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
    fn jxl_place_links_preflight_export_and_batch_work_end_to_end() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 100, "height": 80, "title": "Deck"})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 90, 70]})).unwrap();

        // 1. Export page 0 and facing spread 1 as lossless JPEG XL.
        let page_jxl = s.execute("file.exportJxl", &json!({"page": 0, "scale": 1.0})).unwrap();
        assert_eq!((page_jxl["width"].as_u64(), page_jxl["height"].as_u64()), (Some(100), Some(80)));
        let page_bytes = crate::cmd::file::base64_decode(page_jxl["base64"].as_str().unwrap());
        assert!(designcraft_images::is_jxl(&page_bytes));

        let spread_jxl = s.execute("file.exportJxl", &json!({"spread": 1, "scale": 1.0})).unwrap();
        assert_eq!((spread_jxl["width"].as_u64(), spread_jxl["height"].as_u64()), (Some(200), Some(80)));
        let spread_bytes = crate::cmd::file::base64_decode(spread_jxl["base64"].as_str().unwrap());
        assert!(designcraft_images::is_jxl(&spread_bytes));

        // 2. Place a linked JXL file from disk, check Links (list, update, relink, unembed) and Preflight.
        let dir = tempfile::tempdir().unwrap();
        let img_a = dir.path().join("photo-a.jxl");
        let img_b = dir.path().join("photo-b.jxl");
        std::fs::write(&img_a, &page_bytes).unwrap();
        std::fs::write(&img_b, &spread_bytes).unwrap();
        let placed = s.execute("file.place", &json!({"path": img_a.to_str().unwrap(), "x": 10, "y": 10})).unwrap();
        let aid = placed["asset"].as_u64().unwrap();
        assert_eq!(s.doc().unwrap().doc.assets[&designcraft_doc::AssetId(aid)].mime, "image/jxl");
        let links = s.execute("links.list", &json!({})).unwrap();
        assert_eq!(links[0]["name"], "photo-a.jxl");
        assert_eq!(links[0]["status"], "ok");
        assert_eq!(links[0]["pixels"], json!([100, 80]));

        // Preflight warns that placed JPEG XL images are converted on PDF export.
        let pre = s.execute("preflight.run", &json!({})).unwrap();
        assert!(
            pre["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "jxlPdfConversion" && i["severity"] == "warning"),
            "expected jxlPdfConversion warning in {pre}"
        );

        // Relink to another JXL updates name and pixel dimensions cleanly.
        s.execute("links.relink", &json!({"asset": aid, "path": img_b.to_str().unwrap()})).unwrap();
        assert_eq!(s.doc().unwrap().doc.assets[&designcraft_doc::AssetId(aid)].mime, "image/jxl");
        let relinked = s.execute("links.list", &json!({})).unwrap();
        assert_eq!(relinked[0]["name"], "photo-b.jxl");
        assert_eq!(relinked[0]["pixels"], json!([200, 80]));

        // Modifying the linked JXL on disk marks it modified; links.update reloads it.
        std::fs::write(&img_b, &page_bytes).unwrap();
        s.execute("links.update", &json!({"asset": aid})).unwrap();
        let updated = s.execute("links.list", &json!({})).unwrap();
        assert_eq!(updated[0]["status"], "ok");
        assert_eq!(updated[0]["pixels"], json!([100, 80]));

        // Embed then unembed (including an extensionless name, exercising the MIME->ext map) writes `.jxl`.
        s.execute("links.embed", &json!({"asset": aid})).unwrap();
        let unembed_dir = dir.path().join("out");
        std::fs::create_dir_all(&unembed_dir).unwrap();
        let un = s.execute("links.unembed", &json!({"asset": aid, "dir": unembed_dir.to_str().unwrap()})).unwrap();
        assert!(un["path"].as_str().unwrap().ends_with(".jxl"), "{un}");
        let embedded = s.execute("file.place", &json!({"base64": page_jxl["base64"], "name": "bare-jxl", "x": 10, "y": 10})).unwrap();
        let un_bare = s.execute("links.unembed", &json!({"asset": embedded["asset"], "dir": unembed_dir.to_str().unwrap()})).unwrap();
        assert!(un_bare["path"].as_str().unwrap().ends_with("bare-jxl.jxl"), "{un_bare}");

        // PDF export succeeds with the placed JXL image.
        let pdf = s.execute("file.exportPdf", &json!({"pages": "1"})).unwrap();
        assert!(pdf["bytes"].as_u64().unwrap() > 0);

        // edit.pasteImage accepts a JXL payload with .jxl name.
        let pasted = s.execute("edit.pasteImage", &json!({"base64": page_jxl["base64"], "name": "clip.jxl"})).unwrap();
        assert!(pasted["asset"].as_u64().is_some());

        // Batch export supports format "jxl" for both pages and spreads.
        let batch = s
            .execute(
                "file.exportBatch",
                &json!({"job": {"versions": [
                    {"name": "JXL Pages", "format": "jxl", "ppi": 72.0},
                    {"name": "JXL Spreads", "format": "jxl", "ppi": 72.0, "spreads": true}
                ]}}),
            )
            .unwrap();
        let files = batch["files"].as_array().unwrap();
        // 3 individual pages + 2 spreads (page 1 alone, facing pages 2-3 together).
        assert_eq!(files.len(), 5, "{files:?}");
        assert!(files.iter().all(|f| f["path"].as_str().unwrap().ends_with(".jxl")));
        let spread_file = files.last().unwrap();
        let bytes = crate::cmd::file::base64_decode(spread_file["base64"].as_str().unwrap());
        assert_eq!(designcraft_images::pixel_size(&bytes), Some((200, 80)));
    }

    #[test]
    fn jxl_parent_page_preflight_and_idml_round_trip() {
        let graphic = |asset| designcraft_doc::Graphic {
            asset,
            size: (100.0, 80.0),
            xf: designcraft_geom::Affine::IDENTITY,
            layer_options: None,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
        };
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "width": 100, "height": 80})).unwrap();
        let page_jxl = s.execute("file.exportJxl", &json!({"page": 0, "scale": 1.0})).unwrap();
        let page_bytes = crate::cmd::file::base64_decode(page_jxl["base64"].as_str().unwrap());

        // 1. A JXL graphic placed only on an applied parent page still triggers jxlPdfConversion.
        {
            let doc = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let lid = doc.default_layer();
            let aid = designcraft_doc::AssetId(doc.alloc());
            doc.assets.insert(
                aid,
                std::sync::Arc::new(designcraft_doc::Asset {
                    id: aid,
                    name: "parent-logo.jxl".into(),
                    mime: "image/jxl".into(),
                    data: designcraft_doc::AssetData::embedded(page_bytes.clone()),
                    pixels: Some((100, 80)),
                    ..Default::default()
                }),
            );
            let id = designcraft_doc::ItemId(doc.alloc());
            let mut item = designcraft_doc::Item::new(
                id,
                lid,
                designcraft_doc::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(10.0, 10.0, 60.0, 50.0)),
            );
            item.content = designcraft_doc::Content::Graphic(graphic(aid));
            doc.insert_item(designcraft_doc::SpreadRef::Parent(0), item, None).unwrap();
        }
        let pre = s.execute("preflight.run", &json!({})).unwrap();
        let jxl_issues: Vec<_> = pre["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "jxlPdfConversion").collect();
        assert_eq!(jxl_issues.len(), 1, "expected one jxlPdfConversion warning for applied parent graphic in {pre}");

        // 2. IDML export + re-import preserves image/jxl for both embedded and missing-linked JXL assets.
        let mut d =
            designcraft_doc::Document::new(&designcraft_doc::build::NewDocument { pages: 1, width: 100.0, height: 80.0, ..Default::default() });
        let lid = d.default_layer();
        for (name, data, link) in [
            ("embedded.jxl", designcraft_doc::AssetData::embedded(page_bytes), None),
            ("missing.jxl", designcraft_doc::AssetData::embedded(Vec::new()), Some("/nonexistent/missing.jxl".to_string())),
        ] {
            let aid = designcraft_doc::AssetId(d.alloc());
            d.assets.insert(
                aid,
                std::sync::Arc::new(designcraft_doc::Asset {
                    id: aid,
                    name: name.into(),
                    mime: "image/jxl".into(),
                    link,
                    data,
                    pixels: Some((100, 80)),
                    ..Default::default()
                }),
            );
            let id = designcraft_doc::ItemId(d.alloc());
            let mut item = designcraft_doc::Item::new(
                id,
                lid,
                designcraft_doc::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(10.0, 10.0, 60.0, 50.0)),
            );
            item.content = designcraft_doc::Content::Graphic(graphic(aid));
            d.insert_item(designcraft_doc::SpreadRef::Doc(0), item, None).unwrap();
        }
        let idml = designcraft_idml::export_idml(&d);
        let back = designcraft_idml::import_idml(&idml).unwrap();
        assert_eq!(back.assets.len(), 2);
        assert!(back.assets.values().all(|a| a.mime == "image/jxl"), "expected image/jxl after IDML round-trip: {:?}", back.assets);

        // 3. An anchored JXL graphic in a text frame triggers jxlPdfConversion while its host prints.
        let mut s2 = Session::new();
        s2.execute("file.new", &json!({"pages": 1, "width": 300, "height": 200})).unwrap();
        let host = s2.execute("frame.create", &json!({"rect": [20, 20, 280, 180], "content": "text", "text": "Before after."})).unwrap();
        let host_id = host["id"].as_u64().unwrap();
        let placed = s2.execute("file.place", &json!({"base64": page_jxl["base64"], "name": "inline.jxl", "x": 20, "y": 20, "width": 40})).unwrap();
        let placed_id = placed["id"].as_u64().unwrap();
        let sid = s2.doc().unwrap().doc.item(designcraft_doc::ItemId(host_id)).unwrap().text_frame().unwrap().story;
        s2.execute("anchored.insert", &json!({"ids": [placed_id], "story": sid.0, "pos": 7})).unwrap();
        let pre_anchored = s2.execute("preflight.run", &json!({})).unwrap();
        assert!(
            pre_anchored["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "jxlPdfConversion" && i["item"].as_u64() == Some(placed_id)),
            "expected jxlPdfConversion warning for anchored JXL graphic in {pre_anchored}"
        );
        s2.execute("object.attributes", &json!({"ids": [host_id], "nonprinting": true})).unwrap();
        let pre_nonprinting = s2.execute("preflight.run", &json!({})).unwrap();
        assert!(
            !pre_nonprinting["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "jxlPdfConversion"),
            "nonprinting host frame should suppress anchored jxlPdfConversion in {pre_nonprinting}"
        );
    }

    #[test]
    fn placed_jxl_exports_as_png_in_epub_and_html_and_warns_when_unusable() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "width": 100, "height": 80})).unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [10, 10, 90, 70]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [rect["id"]]})).unwrap();
        let page_jxl = s.execute("file.exportJxl", &json!({"page": 0, "scale": 1.0})).unwrap();

        let mut s2 = Session::new();
        s2.execute("file.new", &json!({"pages": 1, "width": 200, "height": 200})).unwrap();
        s2.execute("file.place", &json!({"base64": page_jxl["base64"], "name": "hero.jxl", "x": 10, "y": 10, "width": 80})).unwrap();

        let epub = s2.execute("file.exportEpub", &json!({})).unwrap();
        let epub_bytes = crate::cmd::file::base64_decode(epub["base64"].as_str().unwrap());
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub_bytes)).unwrap();
        let mut opf = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("OEBPS/content.opf").unwrap(), &mut opf).unwrap();
        assert!(opf.contains("media-type=\"image/png\""), "expected PNG manifest entry in {opf}");
        assert!(!opf.contains("image/jxl"), "EPUB manifest must not emit non-core image/jxl: {opf}");
        let png_name = zip
            .file_names()
            .filter_map(std::result::Result::ok)
            .find(|n| n.ends_with(".png"))
            .expect("expected converted PNG file inside EPUB")
            .into_owned();
        let mut png_bytes = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name(&png_name).unwrap(), &mut png_bytes).unwrap();
        assert!(png_bytes.starts_with(b"\x89PNG"), "expected PNG payload for {png_name}");

        let html = s2.execute("file.exportHtml", &json!({})).unwrap();
        let html_text = html["text"].as_str().unwrap();
        assert!(html_text.contains("data:image/png;base64,"), "expected PNG data URI in HTML");
        assert!(!html_text.contains("image/jxl"), "HTML must not embed raw image/jxl");

        // Both truncated and empty embedded assets tagged as image/jxl are omitted with a warning
        // rather than emitted raw or silently skipped without warning.
        for (name, payload) in [("broken.jxl", vec![0xFF, 0x0A, 0x00]), ("empty.jxl", Vec::new())] {
            let mut s3 = Session::new();
            s3.execute("file.new", &json!({"pages": 1, "width": 200, "height": 200})).unwrap();
            {
                let d = std::sync::Arc::make_mut(&mut s3.doc_mut().unwrap().doc);
                let aid = designcraft_doc::AssetId(d.alloc());
                d.assets.insert(
                    aid,
                    std::sync::Arc::new(designcraft_doc::Asset {
                        id: aid,
                        name: name.into(),
                        mime: "image/jxl".into(),
                        data: designcraft_doc::AssetData::embedded(payload),
                        ..Default::default()
                    }),
                );
                let id = designcraft_doc::ItemId(d.alloc());
                let mut item = designcraft_doc::Item::new(
                    id,
                    d.default_layer(),
                    designcraft_doc::Shape::Rectangle,
                    designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(10.0, 10.0, 60.0, 50.0)),
                );
                item.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
                    asset: aid,
                    size: (50.0, 40.0),
                    xf: designcraft_geom::Affine::IDENTITY,
                    clip: None,
                    auto_fit: Default::default(),
                    fit_align: 4,
                    crop: [0.0; 4],
                    wrap: Default::default(),
                    fill: Default::default(),
                    layer_options: None,
                });
                d.insert_item(designcraft_doc::SpreadRef::Doc(0), item, None).unwrap();
            }
            let broken_epub = s3.execute("file.exportEpub", &json!({})).unwrap();
            let warns = broken_epub["warnings"].as_array().unwrap();
            assert!(
                warns.iter().any(|w| w.as_str().is_some_and(|s| s.contains(name) && s.contains("JPEG XL"))),
                "expected warning for unusable JXL `{name}` in {warns:?}"
            );
            let broken_bytes = crate::cmd::file::base64_decode(broken_epub["base64"].as_str().unwrap());
            let mut broken_zip = zip::ZipArchive::new(std::io::Cursor::new(broken_bytes)).unwrap();
            let mut broken_opf = String::new();
            std::io::Read::read_to_string(&mut broken_zip.by_name("OEBPS/content.opf").unwrap(), &mut broken_opf).unwrap();
            assert!(!broken_opf.contains("image/jxl"), "unusable JXL `{name}` must not leak into EPUB manifest: {broken_opf}");
            let broken_html = s3.execute("file.exportHtml", &json!({})).unwrap();
            let html_warns = broken_html["warnings"].as_array().unwrap();
            assert!(
                html_warns.iter().any(|w| w.as_str().is_some_and(|s| s.contains(name) && s.contains("JPEG XL"))),
                "expected HTML warning for unusable JXL `{name}` in {html_warns:?}"
            );
            assert!(!broken_html["text"].as_str().unwrap().contains("image/jxl"), "unusable JXL `{name}` must not leak into HTML");
        }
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
