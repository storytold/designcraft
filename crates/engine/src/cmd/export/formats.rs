use super::flatten::{rasterize_where, threaded_within};
use super::hidden::{with_skipped, without_hidden};
use super::pdf::pages_param;
use super::{Arc, Cow, EngineError, Result, Session, Value, bad, json, str_param};

pub(super) fn print_booklet(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        if booklet_print_requested(p)? {
            let title = s.doc()?.doc.title.clone();
            crate::cmd::print::build_job("file.printBooklet", &booklet_job_params(p, false), title, craft_print::backend())?;
            return Err(bad("file.printBooklet", "printing isn't available on the web: export a PDF and print it"));
        }
        print_booklet_with(s, p)
    }
    #[cfg(not(target_arch = "wasm32"))]
    print_booklet_with(s, p, craft_print::submit)
}

/// Whether `p` asks for the booklet to be printed; `print` with a `path` is refused.
fn booklet_print_requested(p: &Value) -> Result<bool> {
    const ID: &str = "file.printBooklet";
    let print = match p.get("print") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(ID, "`print` must be a boolean")),
    };
    let path = match p.get("path") {
        None | Some(Value::Null) => false,
        Some(Value::String(_)) => true,
        Some(_) => return Err(bad(ID, "`path` must be a string")),
    };
    if print && path {
        return Err(bad(ID, "`path` and `print` can't be combined"));
    }
    if !print
        && let Some(k) = ["printer", "copies", "collate", "duplex", "scaling", "grayscale", "driverOptions", "dryRun"]
            .into_iter()
            .find(|k| !matches!(p.get(*k), None | Some(Value::Null)))
    {
        return Err(bad(ID, format!("`{k}` is for printing: add `print: true`")));
    }
    Ok(print)
}

/// `p` with `duplex` set to a concrete value: "auto" (or none) is two-sided, flipping on the short
/// edge of a landscape sheet and the long edge of a portrait one.
fn booklet_job_params(p: &Value, landscape_sheet: bool) -> Value {
    match p.get("duplex") {
        None | Some(Value::Null) => {}
        Some(Value::String(d)) if d == "auto" => {}
        Some(_) => return p.clone(),
    }
    crate::cmd::with_param(p, "duplex", json!(if landscape_sheet { "shortEdge" } else { "longEdge" }))
}

#[cfg(not(target_arch = "wasm32"))]
fn print_booklet_with(
    s: &mut Session,
    p: &Value,
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    print_booklet_impl(s, p, Some(&mut submit))
}

#[cfg(target_arch = "wasm32")]
fn print_booklet_with(s: &mut Session, p: &Value) -> Result<Value> {
    print_booklet_impl(s, p)
}

#[cfg(not(target_arch = "wasm32"))]
type Submit<'a> = Option<&'a mut dyn FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>>;

fn print_booklet_impl(s: &mut Session, p: &Value, #[cfg(not(target_arch = "wasm32"))] submit: Submit<'_>) -> Result<Value> {
    const ID: &str = "file.printBooklet";
    // On the web `print_booklet` has already refused a print.
    #[cfg(not(target_arch = "wasm32"))]
    let print = booklet_print_requested(p)?;
    let kind = match str_param(p, "type").unwrap_or("saddleStitch") {
        "saddleStitch" => designcraft_pdf::BookletKind::SaddleStitch,
        "twoUpConsecutive" | "twoUp" => designcraft_pdf::BookletKind::TwoUpConsecutive,
        t => {
            return Err(bad(ID, format!("unknown type `{t}` (saddleStitch, twoUpConsecutive)")));
        }
    };
    let st = s.doc()?;
    let space_between = p.get("spaceBetween").and_then(Value::as_f64).unwrap_or(0.0);
    // Past the largest sheet a gap can only collapse the pages to nothing when fitted to a paper.
    if space_between > 14_400.0 {
        return Err(bad(ID, "`spaceBetween` is at most 14400 pt"));
    }
    let paper = booklet_paper(p, &st.doc)?;
    let (pages, skipped) = without_hidden(ID, &st.doc, None)?;
    let mut notes = Vec::new();
    let has = |key: &str| !matches!(p.get(key), None | Some(Value::Null));
    if paper.is_none() && has("orientation") {
        notes.push("`orientation` has no effect without `paper`: the sheet is the printer spread's own size".to_string());
    }
    #[cfg(not(target_arch = "wasm32"))]
    let (job, dry_run) = if print {
        let dry_run = crate::cmd::print::bool_opt(ID, p, "dryRun", false)?;
        let landscape = paper.map_or_else(|| booklet_spread_is_landscape(&st.doc, space_between), |(w, h)| w > h);
        let job = crate::cmd::print::build_job(ID, &booklet_job_params(p, landscape), st.doc.title.clone(), craft_print::backend())?;
        // The job has no paper field: the printer feeds its own paper, whatever size the sheets are.
        if paper.is_some() {
            notes.push(
                "the print job can't choose the paper: the printer uses its own paper setting, so set the same paper size on the printer".to_string(),
            );
        }
        (Some(job), dry_run)
    } else {
        (None, false)
    };
    let opts = designcraft_pdf::BookletOptions { kind, space_between, title: None, paper, pages };
    let r = designcraft_pdf::export_booklet(&crate::cmd::interchange::with_pdf_boxes(&st.doc), &s.cache, &opts)
        .map_err(|e| EngineError::Other(e.to_string()))?;
    let mut warnings = r.warnings.clone();
    warnings.extend(notes);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(job) = job {
        let command = craft_print::command_preview(&job).map_err(|e| bad(ID, e.to_string()))?;
        if !dry_run && let Some(submit) = submit {
            submit(&r.bytes, &job).map_err(|e| bad(ID, e.to_string()))?;
        }
        let out = json!({"printer": job.printer, "copies": job.copies, "sheets": r.pages, "bytes": r.bytes.len(), "command": command, "warnings": warnings});
        return Ok(with_skipped(out, skipped));
    }
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &r.bytes).map_err(EngineError::Other)?;
            Ok(with_skipped(json!({"path": path, "bytes": r.bytes.len(), "sheets": r.pages, "warnings": warnings}), skipped))
        }
        None => Ok(with_skipped(
            json!({"base64": crate::cmd::file::base64_encode(&r.bytes), "bytes": r.bytes.len(), "sheets": r.pages, "warnings": warnings}),
            skipped,
        )),
    }
}

/// Print Booklet's sheet: `paper` (a page-size preset name, or `[width, height]` in points) turned
/// to `orientation`; without one, the orientation of the printer spread (two pages and the
/// `spaceBetween` gap, as the writer lays it out; wider than tall: landscape). No `paper`: `None`,
/// the sheet is the spread's own size.
fn booklet_paper(p: &Value, doc: &designcraft_doc::Document) -> Result<Option<(f64, f64)>> {
    const ID: &str = "file.printBooklet";
    let orientation = match p.get("orientation") {
        None | Some(Value::Null) => None,
        Some(Value::String(o)) if matches!(o.as_str(), "landscape" | "portrait") => Some(o.as_str()),
        Some(Value::String(o)) => return Err(bad(ID, format!("unknown orientation `{o}` (portrait, landscape)"))),
        Some(o) => return Err(bad(ID, format!("`orientation`: \"portrait\" or \"landscape\", not {o}"))),
    };
    let (w, h) = match p.get("paper") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(name)) => {
            let pr = designcraft_doc::build::PRESETS
                .iter()
                .find(|x| x.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| bad(ID, format!("no paper size `{name}`")))?;
            (pr.width, pr.height)
        }
        Some(v) => match v.as_array().map(|a| a.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()) {
            Some(Some(wh)) if wh.len() == 2 && wh.iter().all(|x| x.is_finite() && *x >= 1.0 && *x <= 14_400.0) => (wh[0], wh[1]),
            _ => return Err(bad(ID, "`paper`: a page-size preset name or [width, height] in points (1–14400)")),
        },
    };
    let landscape = match orientation {
        Some(o) => o == "landscape",
        None => booklet_spread_is_landscape(doc, p.get("spaceBetween").and_then(Value::as_f64).unwrap_or(0.0)),
    };
    let (short, long) = (w.min(h), w.max(h));
    Ok(Some(if landscape { (long, short) } else { (short, long) }))
}

/// Whether Print Booklet's printer spread, as the writer lays it out (two pages side by side, each
/// as wide as the widest page, with `space_between` (a negative gap is none) between them, and as
/// tall as the tallest page; the pages on hidden spreads left out), is wider than tall: the paper orientation it takes by default. With
/// pages of different shapes, that size is no single page's.
pub fn booklet_spread_is_landscape(doc: &designcraft_doc::Document, space_between: f64) -> bool {
    let (mut pw, mut ph) = (0.0f64, 0.0f64);
    for page in doc.spreads.iter().filter(|s| !s.hidden).flat_map(|s| &s.pages) {
        pw = pw.max(page.width);
        ph = ph.max(page.height);
    }
    2.0 * pw + space_between.max(0.0) > ph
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
    let mut metadata_changed = false;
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
        let modified = !got.proxied && got.warning.is_some();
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
            if modified {
                a.metadata = designcraft_images::extract_metadata(&bytes);
                metadata_changed = true;
            }
            a.data = designcraft_doc::AssetData::embedded(data);
        }
    }
    if metadata_changed && crate::cmd::captions::has_live(&out) && crate::cmd::captions::refresh_live(out.to_mut()) {
        let todo = crate::autosize::candidates(&out, Some(d));
        if !todo.is_empty() {
            crate::autosize::fit(out.to_mut(), todo);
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
    let (raster, rasterized) = rasterize_where(&st.doc, &s.cache, 300.0, true, |it| {
        !threaded_within(&st.doc, it, 0) && (it.export_options.rasterize || (auto && designcraft_pptx::needs_raster(&st.doc, it)))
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
    let fixed = p.get("fixedLayout").and_then(Value::as_bool).unwrap_or(false);
    let want_cover = p.get("cover").and_then(Value::as_bool).unwrap_or(false);
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = designcraft_render::default_threads();
    let ropts = designcraft_render::RenderOptions { printing_only: true, ..Default::default() };
    let target = if fixed { designcraft_doc::ExportTarget::EpubFixed } else { designcraft_doc::ExportTarget::Epub };
    let mut warnings: Vec<String> = crate::cmd::buttons::export_warnings(&st.doc, target);
    let first = shown.first().copied().unwrap_or(0);
    // A cover image file (PNG or JPEG), else the first page rendered when `cover` asks for it.
    let cover = match p.get("coverImage").and_then(Value::as_str).filter(|_| !fixed) {
        Some(path) => {
            Some(crate::cmd::datamerge::read_path_capped(path, crate::cmd::datamerge::MAX_IMAGE_FILE_BYTES).map_err(crate::EngineError::Other)?)
        }
        None => (want_cover && !fixed).then(|| rr.render_page(&st.doc, &s.cache, first, 2.0, false, &ropts).map(|img| img.to_png())).flatten(),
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
    let (prepped, eps_warnings) = eps_previews(&st.doc);
    warnings.extend(eps_warnings);
    // Object Export Options › Rasterize: those objects go in as images (after live captions refresh).
    let (raster, _) = rasterize_where(&prepped, &s.cache, 144.0, false, |it| it.export_options.rasterize && !threaded_within(&prepped, it, 0));
    let epub_doc: &designcraft_doc::Document = raster.as_ref().unwrap_or(prepped.as_ref());
    let epub_doc = with_xref_pages(epub_doc, &prepped, &s.cache);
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

    /// A chosen paper size and orientation set each sheet's size; a printer spread larger than the paper
    /// is scaled down to fit inside it.
    #[test]
    fn booklet_on_a_paper_size_fits_the_spread_on_the_sheet() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "Letter", "pages": 4})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        let sheets = |s: &mut Session, p: serde_json::Value| {
            let r = s.execute("file.printBooklet", &p).unwrap();
            let bytes = crate::cmd::file::base64_decode(r["base64"].as_str().unwrap());
            (designcraft_render::pdf_page_sizes(&bytes).unwrap(), bytes)
        };
        let (wide, bytes) = sheets(&mut s, json!({"paper": "A4"}));
        let (tall, _) = sheets(&mut s, json!({"paper": "A4", "orientation": "portrait"}));
        let (custom, _) = sheets(&mut s, json!({"paper": [500, 400], "orientation": "landscape"}));
        let (spread, _) = sheets(&mut s, json!({}));
        assert!(wide[0].0 > wide[0].1, "a spread of two pages takes landscape paper: {wide:?}");
        assert_eq!((wide[0].0.round(), wide[0].1.round()), (tall[0].1.round(), tall[0].0.round()), "portrait turns the same paper");
        assert_eq!((custom[0].0.round(), custom[0].1.round()), (500.0, 400.0));
        assert!(wide[0].0 < spread[0].0 && wide[0].1 < spread[0].1, "A4 is smaller than two Letter pages: {wide:?} {spread:?}");
        // Page 1's box sits in the right half of the scaled-down spread, not where it lies on the unscaled one.
        let (sw, sh) = wide[0];
        let k = (sw / 1224.0).min(sh / 792.0);
        let (ox, oy) = ((sw - 1224.0 * k) / 2.0, (sh - 792.0 * k) / 2.0);
        let px = designcraft_render::decode_pixmap_page(&bytes, 0).expect("rasterised");
        let at = |x: f64, y: f64| px.sample((x / sw * px.width() as f64) as u16, (y / sh * px.height() as f64) as u16);
        let (ink, unscaled) = (at(ox + (612.0 + 200.0) * k, oy + 200.0 * k), at(612.0 + 108.0, 290.0));
        assert!(ink.a > 200 && ink.r < 60, "page 1's box is scaled with its spread: {ink:?}");
        assert!(unscaled.a < 30 || unscaled.r > 200, "nothing at the unscaled position: {unscaled:?}");
        for bad in [
            json!({"paper": "No Such Paper"}),
            json!({"paper": [0, 100]}),
            json!({"paper": "A4", "orientation": "sideways"}),
            json!({"orientation": "sideways"}),
            json!({"paper": "A4", "orientation": false}),
        ] {
            assert!(s.execute("file.printBooklet", &bad).is_err(), "{bad}");
        }
    }

    /// The default orientation follows the printer spread the writer builds, gap included.
    #[test]
    fn booklet_paper_orientation_counts_the_gap() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 620, "pages": 4})).unwrap();
        let sheet = |s: &mut Session, p: serde_json::Value| {
            let r = s.execute("file.printBooklet", &p).unwrap();
            designcraft_render::pdf_page_sizes(&crate::cmd::file::base64_decode(r["base64"].as_str().unwrap())).unwrap()[0]
        };
        let gapped = sheet(&mut s, json!({"paper": "A4", "spaceBetween": 30}));
        let tight = sheet(&mut s, json!({"paper": "A4", "spaceBetween": 0}));
        assert!(gapped.0 > gapped.1, "a 630 pt wide spread takes landscape paper: {gapped:?}");
        assert!(tight.0 < tight.1, "a 600 pt wide spread under 620 pt pages takes portrait paper: {tight:?}");
    }

    /// Printing sends the booklet's PDF to one job; Automatic two-sided flips on the short edge of a
    /// landscape sheet and the long edge of a portrait one, and an explicit choice wins.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn booklet_prints_as_one_two_sided_job() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let print = |s: &mut Session, p: serde_json::Value| {
            let mut jobs = Vec::new();
            let r = super::print_booklet_with(s, &p, |pdf, job| {
                jobs.push((pdf.to_vec(), job.clone()));
                Ok("ok".into())
            });
            (r, jobs)
        };
        let (r, jobs) = print(&mut s, json!({"print": true, "printer": "Office", "copies": 2}));
        let r = r.unwrap();
        assert_eq!(jobs.len(), 1);
        let (pdf, job) = &jobs[0];
        assert_eq!(designcraft_render::pdf_page_sizes(pdf).unwrap().len() as u64, r["sheets"].as_u64().unwrap());
        assert_eq!((job.printer.as_deref(), job.copies), (Some("Office"), 2));
        assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge), "two portrait pages side by side make a landscape sheet");
        assert!(r["command"].is_array() && r["bytes"].as_u64() == Some(pdf.len() as u64));
        let (_, jobs) = print(&mut s, json!({"print": true, "paper": "A4", "orientation": "portrait", "duplex": "auto"}));
        assert_eq!(jobs[0].1.duplex, Some(craft_print::Duplex::LongEdge));
        let (_, jobs) = print(&mut s, json!({"print": true, "duplex": "off"}));
        assert_eq!(jobs[0].1.duplex, Some(craft_print::Duplex::Off));
        let (r, jobs) = print(&mut s, json!({"print": true, "dryRun": true}));
        assert!(jobs.is_empty() && r.unwrap()["command"].is_array(), "a dry run submits nothing");
        for dry in [json!("true"), json!(1)] {
            let (r, jobs) = print(&mut s, json!({"print": true, "dryRun": dry}));
            assert!(r.is_err() && jobs.is_empty(), "a dryRun that isn't a boolean is refused, not read as false");
        }
        let (r, _) = print(&mut s, json!({"print": true, "dryRun": true, "duplex": "sideways"}));
        let e = r.unwrap_err().to_string();
        assert!(e.contains("file.printBooklet") && e.contains("auto"), "{e}");
        let (r, _) = print(&mut s, json!({"print": true, "dryRun": true, "paper": "A4"}));
        let warned =
            |r: &serde_json::Value, what: &str| r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains(what)));
        assert!(warned(&r.unwrap(), "paper"), "a paper size can't be sent to the printer");
        let (r, _) = print(&mut s, json!({"orientation": "portrait"}));
        assert!(warned(&r.unwrap(), "orientation"), "an orientation without a paper is said to do nothing");
        let (r, jobs) = print(&mut s, json!({"printer": "Office", "copies": 2}));
        assert!(r.is_err() && jobs.is_empty(), "job options without `print` are refused, not dropped");
        let (r, jobs) = print(&mut s, json!({"print": true, "path": "/tmp/x.pdf"}));
        assert!(r.is_err() && jobs.is_empty(), "print and path don't combine");
        let (r, jobs) = print(&mut s, json!({"print": true, "path": 42}));
        assert!(r.is_err() && jobs.is_empty(), "a path that isn't a string is refused, not ignored");
        let (r, _) = print(&mut s, json!({"paper": "A4", "spaceBetween": 1e308}));
        assert!(r.is_err(), "a gap wider than any sheet is refused, not written as empty sheets");
        let (r, jobs) = print(&mut s, json!({}));
        assert!(r.unwrap()["base64"].is_string() && jobs.is_empty(), "without print the booklet is returned");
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
