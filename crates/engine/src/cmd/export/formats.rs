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

/// Base64 PNG `file.exportPng` returns in all when it is given no `path`. Every page is held in
/// the response at once, where a path export holds one page at a time and lets go: a text-filled
/// letter page is 5 MiB of base64 at 300 ppi and 22 MiB at 1200 ppi (measured), so a long
/// document inline is hundreds of megabytes of process memory. The renderer's own limit is per
/// page and cannot see the total (noted in review). An export that needs more has a `path`.
const MAX_INLINE_PNG_BYTES: usize = 128 << 20;

/// `so_far` plus the base64 that `png` bytes encode to, or an error when the pages come to more
/// than `limit` of it. The length is projected from the PNG rather than measured after encoding,
/// so the limit is not passed in order to discover it.
fn inline_total(id: &str, so_far: usize, png: usize, limit: usize) -> Result<usize> {
    let total = so_far.saturating_add(png.div_ceil(3) * 4);
    if total > limit {
        return Err(bad(
            id,
            format!(
                "these pages come to more than {} MiB of base64, which is all this export returns at once: give it a `path` to write the files to, or export fewer pages",
                limit >> 20
            ),
        ));
    }
    Ok(total)
}

/// `file.exportPng`: each page as its own PNG, optionally with a transparent background (#1581).
///
/// InDesign's Export ▸ PNG writes one file per page with the page number appended, and its
/// Background setting is White or Transparent. Transparent means no canvas fill *and* no paper
/// fill: paper is what makes a page opaque, so a transparent export leaves the alpha of whatever
/// the artwork draws.
pub(super) fn export_png(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.exportPng";
    const MIN_PPI: f64 = 72.0;
    const MAX_PPI: f64 = 1200.0;
    let st = s.doc()?;
    let count = st.doc.page_count();
    let pages = pages_param(ID, p, count)?.unwrap_or_else(|| (0..count).collect());
    if pages.is_empty() {
        return Err(bad(ID, "no pages to export"));
    }
    let ppi = match p.get("ppi") {
        None | Some(Value::Null) => 300.0,
        Some(v) => v
            .as_f64()
            .filter(|v| v.is_finite() && (MIN_PPI..=MAX_PPI).contains(v))
            .ok_or_else(|| bad(ID, format!("ppi must be a number from {MIN_PPI} to {MAX_PPI}, not {v}")))?,
    };
    // A switch given as anything but true or false is refused, as an out-of-range `ppi` is:
    // `"true"` or `1` read as false exported without what was asked for (noted in review).
    let flag = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(bad(ID, format!("{k} must be true or false, not {v}"))),
    };
    let (transparent, bleed) = (flag("transparent")?, flag("bleed")?);
    let path = str_param(p, "path").map(str::to_string);
    let scale = ppi / 72.0;
    // Paper is artwork: a transparent background means not drawing it either, or every page would
    // be an opaque rectangle of paper colour.
    let opts = designcraft_render::RenderOptions { printing_only: true, paper: !transparent, ..Default::default() };
    let background = (!transparent).then_some([255, 255, 255, 255]);

    let mut renderer = designcraft_render::Renderer::new();
    let mut out = Vec::new();
    let mut inline = 0;
    for &abs in &pages {
        // The rendered pixels are let go once encoded, before the PNG is written or turned into
        // base64, so a page never holds both at once (noted in review).
        let (width, height, bytes) = {
            let img = renderer
                .render_page_on(&st.doc, &s.cache, abs, scale, bleed, &opts, background)
                .ok_or_else(|| bad(ID, format!("page {} is too large to render at {ppi} ppi", abs + 1)))?;
            (img.width, img.height, img.to_png())
        };
        match &path {
            Some(path) => {
                let file = page_file_name(path, abs + 1, pages.len() > 1);
                // Through the helper, which says there is no file system on the web. Skipping
                // only the write there reported a path for a PNG nothing had saved (noted in
                // review).
                write_file(&file, &bytes)?;
                out.push(json!({"path": file, "page": abs + 1, "bytes": bytes.len(), "width": width, "height": height}));
            }
            None => {
                // Before encoding and before keeping it: an export with no path holds every
                // page's base64 at once, and the pages have no aggregate limit of their own.
                inline = inline_total(ID, inline, bytes.len(), MAX_INLINE_PNG_BYTES)?;
                out.push(
                    json!({"page": abs + 1, "base64": crate::cmd::file::base64_encode(&bytes), "bytes": bytes.len(), "width": width, "height": height}),
                );
            }
        }
    }
    let key = if path.is_some() { "files" } else { "images" };
    Ok(json!({key: out, "pages": pages.len()}))
}

/// `page.png` for one page, `page-3.png` for page 3 of several: the number goes before the
/// extension, as InDesign's own export names them.
fn page_file_name(path: &str, page: usize, numbered: bool) -> String {
    if !numbered {
        return path.to_string();
    }
    match path.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.contains(['/', '\\']) => format!("{stem}-{page}.{ext}"),
        _ => format!("{path}-{page}"),
    }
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
}

#[cfg(test)]
mod export_png_tests {
    use serde_json::json;

    use crate::Session;
    use crate::cmd::base64_decode;

    /// An export with no `path` keeps every page's base64 in the response at once, and the
    /// renderer's limit is per page: a text-filled letter page is 5 MiB of base64 at 300 ppi and
    /// 22 MiB at 1200 ppi, so a long document was hundreds of megabytes of process memory with
    /// nothing to stop it (noted in review).
    #[test]
    fn the_pages_an_inline_png_export_returns_are_bounded_in_all() {
        use super::{MAX_INLINE_PNG_BYTES, inline_total};
        const ID: &str = "file.exportPng";

        // The budget is the base64 length, projected from the PNG so that the limit is not passed
        // in order to discover it: three bytes encode to four.
        assert_eq!(inline_total(ID, 0, 3, 8).unwrap(), 4);
        assert_eq!(inline_total(ID, 4, 3, 8).unwrap(), 8, "a total that is exactly the limit is still within it");
        let err = inline_total(ID, 8, 3, 8).unwrap_err().to_string();
        assert!(err.contains("more than 0 MiB of base64"), "{err}");
        assert!(err.contains("`path`"), "it says what to do instead: {err}");
        // A partial group still costs a whole quartet, so the projection never under-counts.
        assert_eq!(inline_total(ID, 0, 1, 4).unwrap(), 4);
        // And the real limit is in megabytes, not in pages: it does not depend on the page count.
        let err = inline_total(ID, MAX_INLINE_PNG_BYTES, 1, MAX_INLINE_PNG_BYTES).unwrap_err().to_string();
        assert!(err.contains("more than 128 MiB"), "{err}");

        // Within the limit nothing changes: four pages at 300 ppi come back whole, inline.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 612, "height": 792, "pages": 4, "facingPages": false})).unwrap();
        let r = s.execute("file.exportPng", &json!({"ppi": 300})).unwrap();
        let images = r["images"].as_array().expect("images").clone();
        assert_eq!(images.len(), 4, "{r}");
        let total: usize = images.iter().map(|i| i["base64"].as_str().unwrap_or("").len()).sum();
        assert!(total > 0 && total < MAX_INLINE_PNG_BYTES, "{total} bytes of base64");
        for (i, image) in images.iter().enumerate() {
            assert_eq!(image["page"], json!(i + 1), "{image}");
            assert!(base64_decode(image["base64"].as_str().unwrap()).starts_with(b"\x89PNG"), "page {} is a PNG", i + 1);
        }
    }

    /// With `path`, every page is its own file, numbered when there are several (`out-1.png`,
    /// `out-2.png`) and named as given for one; each entry gives the file's path, page, byte count
    /// and pixel size, and the file holds those bytes (noted in review: only the naming was tested).
    #[test]
    fn pages_exported_to_a_path_are_files_of_their_own() {
        let dir = std::env::temp_dir().join(format!("dc-export-png-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 100, "height": 50})).unwrap();
        let out = dir.join("out.png").to_string_lossy().into_owned();
        let r = s.execute("file.exportPng", &json!({"path": out, "ppi": 144})).unwrap();
        assert!(r.get("images").is_none(), "{r}");
        let files = r["files"].as_array().expect("files").clone();
        assert_eq!((files.len(), r["pages"].clone()), (2, json!(2)), "{r}");
        for (i, f) in files.iter().enumerate() {
            let path = dir.join(format!("out-{}.png", i + 1));
            assert_eq!(f["path"].as_str(), Some(path.to_string_lossy().as_ref()), "{f}");
            assert_eq!((f["page"].clone(), f["width"].clone(), f["height"].clone()), (json!(i + 1), json!(200), json!(100)), "{f}");
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.starts_with(b"\x89PNG") && f["bytes"] == json!(bytes.len()), "{f}");
        }
        let one = dir.join("single.png").to_string_lossy().into_owned();
        let r = s.execute("file.exportPng", &json!({"path": one, "pages": "2", "ppi": 72})).unwrap();
        assert_eq!((r["files"][0]["path"].as_str(), r["files"][0]["page"].clone()), (Some(one.as_str()), json!(2)), "{r}");
        assert!(std::path::Path::new(&one).is_file() && !dir.join("single-2.png").exists(), "one page keeps the name");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `bleed: true` adds the document bleed on every side; without it the page is its own size
    /// (noted in review: never tested).
    #[test]
    fn bleed_adds_the_document_bleed_on_every_side() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 100, "height": 50, "bleed": 9})).unwrap();
        let size = |s: &mut Session, p| {
            let r = s.execute("file.exportPng", &p).unwrap();
            (r["images"][0]["width"].clone(), r["images"][0]["height"].clone())
        };
        assert_eq!(size(&mut s, json!({"ppi": 72})), (json!(100), json!(50)));
        assert_eq!(size(&mut s, json!({"ppi": 72, "bleed": true})), (json!(118), json!(68)));
        assert_eq!(size(&mut s, json!({"ppi": 144, "bleed": true})), (json!(236), json!(136)), "the bleed scales with the resolution");
    }

    /// `transparent` and `bleed` take true or false only: `"true"` or `1` used to be read as false
    /// and the export went ahead without them (noted in review). Refused, nothing is written.
    #[test]
    fn switches_that_are_not_true_or_false_are_refused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "width": 100, "height": 50})).unwrap();
        let dir = std::env::temp_dir().join(format!("dc-export-png-flags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.png");
        for (k, v) in [("transparent", json!("true")), ("transparent", json!(1)), ("bleed", json!("yes")), ("bleed", json!([true]))] {
            let err = s.execute("file.exportPng", &json!({"path": path.to_string_lossy(), k: v})).unwrap_err().to_string();
            assert!(err.contains(&format!("{k} must be true or false")), "{k} {v}: {err}");
            assert!(!path.exists(), "{k} {v}: nothing written");
        }
        assert!(s.execute("file.exportPng", &json!({"transparent": null, "bleed": false})).is_ok(), "null and false are fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The command offered itself with no document open and then failed at `s.doc()`, unlike
    /// every other document export, which use `has_doc` (noted in review).
    #[test]
    fn exporting_a_png_is_unavailable_until_there_is_a_document() {
        let mut s = Session::new();
        let offered = |s: &Session| s.commands().into_iter().find(|c| c.id == "file.exportPng").expect("the command is listed");
        let before = offered(&s);
        assert!(!before.enabled, "with no document open the command is not offered");
        assert!(before.disabled_reason.is_some(), "and it says why: {:?}", before.disabled_reason);
        assert!(s.execute("file.exportPng", &json!({})).is_err(), "and running it anyway is refused");

        s.execute("file.new", &json!({"pages": 1, "width": 100, "height": 50})).unwrap();
        assert!(offered(&s).enabled, "with a document it is offered");
    }

    /// A page of each: one with a black box, one left empty.
    fn two_pages() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 100, "height": 50})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 90, 40]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        s
    }

    /// The alpha of a corner pixel (away from the artwork) and of the middle (on it).
    fn corner_and_middle(png: &[u8]) -> ((u8, u8), (u8, u8)) {
        let img = designcraft_images::decode_rgba(png).expect("the export is a readable PNG");
        let at = |x: u32, y: u32| {
            let p = img.get_pixel(x, y).0;
            (p[3], p[0])
        };
        (at(2, 2), at(img.width() / 2, img.height() / 2))
    }

    /// Export ▸ PNG wrote the active page only, flattened onto white (#1581). It now writes one
    /// file per page, numbered, at a chosen resolution, and can leave the background transparent.
    #[test]
    fn every_page_is_its_own_png_and_can_be_transparent() {
        let mut s = two_pages();

        // All pages by default, one image each, numbered from 1.
        let r = s.execute("file.exportPng", &json!({"ppi": 72})).unwrap();
        let images = r["images"].as_array().expect("one entry per page").clone();
        assert_eq!((r["pages"].as_u64(), images.len()), (Some(2), 2));
        assert_eq!(images.iter().map(|i| i["page"].as_u64().unwrap()).collect::<Vec<_>>(), vec![1, 2]);
        // 100 x 50 pt at 72 ppi is 100 x 50 px.
        assert_eq!((images[0]["width"].as_u64(), images[0]["height"].as_u64()), (Some(100), Some(50)));

        // The default background is white and opaque, as before.
        let white = base64_decode(images[0]["base64"].as_str().unwrap());
        let ((corner_a, corner_r), (mid_a, mid_r)) = corner_and_middle(&white);
        assert!(corner_a == 255 && corner_r > 200, "the corner is opaque white: alpha {corner_a}, red {corner_r}");
        assert!(mid_a == 255 && mid_r < 60, "the box is drawn: alpha {mid_a}, red {mid_r}");

        // Transparent: the corner has no alpha at all, and the artwork still does.
        let r = s.execute("file.exportPng", &json!({"ppi": 72, "transparent": true, "pages": [1]})).unwrap();
        let clear = base64_decode(r["images"][0]["base64"].as_str().unwrap());
        let ((corner_a, _), (mid_a, mid_r)) = corner_and_middle(&clear);
        assert_eq!(corner_a, 0, "nothing was drawn in the corner, so it is transparent");
        assert!(mid_a == 255 && mid_r < 60, "the box is still opaque black: alpha {mid_a}, red {mid_r}");

        // Resolution: 300 ppi is 300/72 of the pt size.
        let r = s.execute("file.exportPng", &json!({"ppi": 300, "pages": [1]})).unwrap();
        assert_eq!(r["images"][0]["width"].as_u64(), Some((100.0 * 300.0 / 72.0_f64).round() as u64));
        // And a resolution the renderer cannot mean is refused rather than clamped silently.
        assert!(s.execute("file.exportPng", &json!({"ppi": 0})).is_err());
        assert!(s.execute("file.exportPng", &json!({"ppi": 5000})).is_err());
    }

    /// Several pages become numbered files; one page keeps the name it was given.
    #[test]
    fn file_names_carry_the_page_number_only_when_there_are_several() {
        assert_eq!(super::page_file_name("out.png", 3, true), "out-3.png");
        assert_eq!(super::page_file_name("out.png", 1, false), "out.png");
        assert_eq!(super::page_file_name("dir.v2/out", 2, true), "dir.v2/out-2");
        assert_eq!(super::page_file_name("out", 2, true), "out-2");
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
