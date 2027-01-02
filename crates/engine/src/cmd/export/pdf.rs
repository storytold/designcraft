use super::flatten::{flatten, interactive_effects_kept, rasterize_effects, rasterize_layered, shadow_masks, transparent, undecodable_in_effects};
use super::formats::write_file;
use super::hidden::{visible_options, with_skipped};
use super::marks_bleed::{bleed_param, marks_param, slug_param};
use super::{EngineError, PdfOptions, Result, Session, Standard, Value, bad, json, str_param};
use crate::cmd::print::graphics::{Fonts, SendData};
use crate::cmd::print::scope;
use designcraft_doc::FlattenerSettings;
use designcraft_doc::page_range::{PageNumbering, resolve_page_range};
use designcraft_pdf::{CompressionSettings, ImageCodec, ImageCompression, MonoCompression, OutputSettings};

/// The `pages` parameter: a range string of positions ("1-3,5"), a list or a number of 1-based
/// positions. A range of section page names is turned into positions before this, by
/// `pageNumbering` (see `settings::page_numbering`).
pub(crate) fn pages_param(id: &str, p: &Value, page_count: usize) -> Result<Option<Vec<usize>>> {
    Ok(match p.get("pages") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(resolve_page_range(None, s, page_count, PageNumbering::Absolute).map_err(|e| bad(id, e.to_string()))?),
        Some(Value::Array(a)) => {
            let mut v = Vec::new();
            let mut seen = vec![false; page_count];
            for x in a {
                let n = x
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n >= 1 && *n <= page_count)
                    .ok_or_else(|| bad(id, format!("bad page {x}")))?;
                // A page named twice is one page, as `"2,2"` already is: the list says which
                // pages to export, not how many times. `[2, 2]` exported two copies of page 2
                // while `"2,2"` exported one.
                // `n` is in `1..=page_count`, checked above.
                if !std::mem::replace(&mut seen[n - 1], true) {
                    v.push(n - 1);
                }
            }
            Some(v)
        }
        Some(Value::Number(n)) => {
            let n = n
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n >= 1 && *n <= page_count)
                .ok_or_else(|| bad(id, format!("bad page {n}")))?;
            Some(vec![n - 1])
        }
        Some(v) => return Err(bad(id, format!("bad `pages`: {v}"))),
    })
}

/// `v` without its null members, at any depth: a null setting is one left out.
pub(super) fn without_nulls(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), without_nulls(v))).collect()),
        v => v.clone(),
    }
}

/// `v` (at `path`) deserialized as craft-pdf settings type `T`; an unknown key, an unknown choice
/// id or a value of the wrong type is an error naming its key.
fn settings_object<T: Default + serde::Serialize + serde::de::DeserializeOwned>(id: &str, path: &str, v: &Value) -> Result<T> {
    let Value::Object(m) = v else { return Err(bad(id, format!("`{path}` must be an object"))) };
    let known = match serde_json::to_value(T::default()) {
        Ok(Value::Object(known)) => known,
        _ => serde_json::Map::new(),
    };
    for (k, v) in m {
        if !known.contains_key(k) {
            let keys: Vec<&str> = known.keys().map(String::as_str).collect();
            return Err(bad(id, format!("unknown `{path}.{k}` (one of {})", keys.join(", "))));
        }
        if let Err(e) = serde_json::from_value::<T>(json!({ k: v })) {
            return Err(bad(id, format!("bad `{path}.{k}`: {e}")));
        }
    }
    serde_json::from_value(v.clone()).map_err(|e| bad(id, format!("bad `{path}`: {e}")))
}

/// The `compression` parameter (Compression), craft-pdf's settings model. A class that gives
/// `ppi` but no `abovePpi` downsamples above 1.5 × `ppi`. With the legacy `compressImages`, a
/// colour or grey class whose codec is `auto` and which names a quality is JPEG at it (one that
/// names none is JPEG quality 90; see `PdfOptions::compress_images`).
fn compression_param(id: &str, p: &Value, legacy_jpeg: bool) -> Result<CompressionSettings> {
    let v = match p.get("compression") {
        None | Some(Value::Null) => return Ok(CompressionSettings::default()),
        Some(v @ Value::Object(_)) => without_nulls(v),
        Some(v) => return Err(bad(id, format!("bad `compression`: {v} (an object with color, gray and mono classes)"))),
    };
    for (class, c) in v.as_object().into_iter().flatten() {
        let path = format!("compression.{class}");
        match class.as_str() {
            "color" | "gray" => settings_object::<ImageCompression>(id, &path, c).map(drop)?,
            "mono" => settings_object::<MonoCompression>(id, &path, c).map(drop)?,
            _ => {}
        }
    }
    let mut settings: CompressionSettings = settings_object(id, "compression", &v)?;
    designcraft_pdf::check_compression(&settings).map_err(|e| bad(id, e.to_string()))?;
    designcraft_pdf::check_compression_values(&settings).map_err(|e| bad(id, e.to_string()))?;
    let given = |class: &str, key: &str| v.get(class).and_then(|c| c.get(key)).is_some();
    let derived_above = |class: &str, ppi: f64| (given(class, "ppi") && !given(class, "abovePpi")).then_some(ppi * 1.5);
    for (class, c) in [("color", &mut settings.color), ("gray", &mut settings.gray)] {
        if let Some(above) = derived_above(class, c.ppi) {
            c.above_ppi = above;
        }
        if legacy_jpeg && c.compression == ImageCodec::Auto && given(class, "quality") {
            c.compression = ImageCodec::Jpeg;
        }
    }
    if let Some(above) = derived_above("mono", settings.mono.ppi) {
        settings.mono.above_ppi = above;
    }
    Ok(settings)
}

/// The `output` parameter (Output), craft-pdf's settings model: `conversion` and `destination`;
/// the other keys are refused unless left at their defaults (see `designcraft_pdf::check_output`).
/// The destination is a CMYK profile the colour settings already know (built in, or loaded with
/// `color.loadProfile`), or sRGB, which writes every colour as RGB and no CMYK profile (placed
/// PDF and SVG content keeps its own colours, and any CMYK profile they need): reading the
/// options loads nothing.
pub(crate) fn output_param(id: &str, p: &Value) -> Result<OutputSettings> {
    let v = match p.get("output") {
        None | Some(Value::Null) => return Ok(OutputSettings::default()),
        Some(v @ Value::Object(_)) => without_nulls(v),
        Some(v) => return Err(bad(id, format!("bad `output`: {v} (an object with conversion and destination)"))),
    };
    let mut output: OutputSettings = settings_object(id, "output", &v)?;
    designcraft_pdf::check_output(&output).map_err(|e| bad(id, e.to_string()))?;
    let destination = output.destination.trim();
    if !destination.is_empty() && destination != designcraft_pdf::DOCUMENT_CMYK && destination != designcraft_color::cms::SRGB {
        let known =
            designcraft_color::cms::profiles().into_iter().any(|i| i.kind == designcraft_color::cms::ProfileKind::Cmyk && i.name == destination);
        if !known {
            return Err(bad(
                id,
                format!(
                    "`output.destination` `{destination}` is not sRGB or a CMYK profile the colour settings know (load it with color.loadProfile first)"
                ),
            ));
        }
    }
    output.destination = destination.to_string();
    Ok(output)
}

pub(crate) fn options(p: &Value, page_count: usize) -> Result<PdfOptions> {
    options_for("file.exportPdf", p, page_count)
}

/// [`options`], naming command `id` in what it refuses.
pub(crate) fn options_for(id: &str, p: &Value, page_count: usize) -> Result<PdfOptions> {
    let pages = pages_param(id, p, page_count)?;
    let spreads = p.get("spreads").and_then(Value::as_bool).unwrap_or(false);
    let (bleed, bleed_override) = bleed_param(id, p)?;
    let slug = slug_param(id, p)?;
    let marks = marks_param(id, p)?;
    let standard = match str_param(p, "standard") {
        Some(s) => Standard::parse(s).ok_or_else(|| bad(id, format!("unknown `standard` `{s}` (none, x4, x1a, a2b)")))?,
        None => Standard::None,
    };
    let created = match p.get("created") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_i64().ok_or_else(|| bad(id, "`created`: Unix seconds, an integer"))?),
    };
    let compress_images = p.get("compressImages").and_then(Value::as_bool).unwrap_or(false);
    let compression = compression_param(id, p, compress_images)?;
    let send = SendData::parse(id, p)?;
    Ok(PdfOptions {
        pages,
        spreads,
        bleed,
        bleed_override,
        slug,
        marks,
        standard,
        compress_images,
        compress: compression.compress_text,
        placed_compression: send.placed_compression(&compression),
        placeholder_graphics: send == SendData::None,
        font_subset_percent: Fonts::parse(id, p)?.subset_percent(),
        compression,
        output: output_param(id, p)?,
        title: str_param(p, "title").map(str::to_string),
        author: str_param(p, "author").map(str::to_string),
        tagged: p.get("tagged").and_then(Value::as_bool).unwrap_or(false),
        media: p.get("media").and_then(Value::as_bool).unwrap_or(false),
        created,
        scope: scope::scope(id, p)?,
        guides: scope::guides(id, p)?,
        ..PdfOptions::default()
    })
}

/// What the PDF that `pdf_export(s, p)` writes leaves out or draws wrongly, as preflight reports
/// it. Export PDF and Print share it: the PDF a print job sends is the file Export PDF writes.
pub(crate) fn content_warnings(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    p: &Value,
    widget_frames: std::collections::HashSet<designcraft_doc::ItemId>,
) -> Result<Vec<String>> {
    let d = &*options(p, d.page_count())?.scope.document(d);
    // Text the pages have no room for is not in the file: say so, as preflight does (#1465).
    // A spread export puts the whole spread on the sheet, so choosing page 2 exports page 3 as
    // well and page 3's overset is as absent from the file as page 2's would be. The selection
    // is widened to the spreads it touches before the warnings are collected (noted in review).
    let (opts, _) = visible_options(d, p)?;
    let reach = designcraft_pdf::page_reach(d, &opts);
    let warn_pages: Vec<_> = reach.iter().map(|(page, _)| *page).collect();
    Ok(crate::cmd::preflight::content_warnings(d, cache, Some(&warn_pages), reach, widget_frames))
}

/// Warnings an export or a print job lists before "and N more". A document with thousands of
/// overset or glyph-poor frames otherwise returned (and the UI would show) a list of megabytes;
/// the first lines say what is wrong and where it starts.
const MAX_WARNINGS: usize = 200;

/// `warnings` as an export returns them: all of them up to [`MAX_WARNINGS`], then one line saying
/// how many more there are. Export PDF and Print share it, so the same document reports the same.
pub(crate) fn capped(warnings: Vec<String>) -> Vec<String> {
    capped_keeping(warnings, &[])
}

/// [`capped`], but a line in `keep` is never cut and does not count towards the limit: the Print
/// dialog shows a setting's warning only while it is in both of a print's lists.
pub(crate) fn capped_keeping(mut warnings: Vec<String>, keep: &[String]) -> Vec<String> {
    let keep: std::collections::HashSet<&str> = keep.iter().map(String::as_str).collect();
    let (mut listed, mut more) = (0usize, 0usize);
    warnings.retain(|w| {
        if keep.contains(w.as_str()) {
            return true;
        }
        if listed < MAX_WARNINGS {
            listed += 1;
            true
        } else {
            more += 1;
            false
        }
    });
    if more > 0 {
        warnings.push(format!("and {more} more warning{}", if more == 1 { "" } else { "s" }));
    }
    warnings
}

pub(super) fn export_pdf(s: &mut Session, p: &Value) -> Result<Value> {
    let p = &super::settings::effective_params(s, "file.exportPdf", designcraft_doc::OutputKind::PdfExport, p)?;
    let preflight = crate::cmd::preflight::gate(s, "file.exportPdf", p)?;
    let mut r = pdf_export(s, p)?;
    r.warnings.extend(preflight);
    r.warnings.extend(content_warnings(&s.doc()?.doc, &s.cache, p, std::mem::take(&mut r.widget_frames))?);
    r.warnings.extend(crate::cmd::buttons::export_warnings(&s.doc()?.doc, designcraft_doc::ExportTarget::Pdf));
    r.warnings = capped(std::mem::take(&mut r.warnings));
    let (_, skipped) = visible_options(&s.doc()?.doc, p)?;
    let out = match str_param(p, "path") {
        Some(path) => {
            write_file(path, &r.bytes)?;
            json!({"path": path, "bytes": r.bytes.len(), "pages": r.pages, "warnings": r.warnings})
        }
        None => json!({"base64": crate::cmd::base64_encode(&r.bytes), "bytes": r.bytes.len(), "pages": r.pages, "warnings": r.warnings}),
    };
    Ok(with_skipped(out, skipped))
}

/// The settings the `flatten` parameter of command `id` asks for ([`crate::flattener::resolve`]);
/// `None` keeps transparency live.
pub(crate) fn flatten_settings(s: &Session, id: &str, p: &Value) -> Result<Option<FlattenerSettings>> {
    Ok(crate::flattener::resolve(s, id, p.get("flatten"))?.map(|(_, settings)| settings))
}

/// How many placements of `d` that its export still draws have layer visibility overrides: on
/// document spreads, in groups, on the parent pages that show them, anchored in the stories of
/// text frames that print, in the cells and notes of those stories, and graphic cells. A parent
/// page's placement counts once for each page that shows it. Hidden and nonprinting items, the
/// stories only they use, and a story no frame draws any more (its frame replaced by an image,
/// as the transparency flattener and effect rasterization do) count nothing: nothing applies
/// their choice.
fn layer_overrides(d: &designcraft_doc::Document) -> usize {
    let mut seen = std::collections::HashSet::new();
    let mut n: usize = d.spreads.iter().flat_map(|sp| &sp.items).map(|it| item_overrides(d, it, 0, &mut seen)).sum();
    for (si, sp) in d.spreads.iter().enumerate() {
        for pi in 0..sp.pages.len() {
            for shown in d.shown_parent_items(designcraft_doc::SpreadRef::Doc(si), pi) {
                n += item_overrides(d, shown.item, 0, &mut seen);
            }
        }
    }
    n
}

/// Whether the transparency flattener's images show a placement with layer overrides: one of
/// the objects (or the parent items) they were rendered from has one. The renderer ignores the
/// choice, so each image shows the placed PDF at its default layers, whether or not the copy
/// still holds the placement (a threaded frame stays under its image, and so does everything the
/// image covers below the object it replaced).
fn flattened_overrides(d: &designcraft_doc::Document, regions: &[super::flatten::Covered]) -> bool {
    use designcraft_doc::SpreadRef;
    regions.iter().any(|c| {
        let Some(sp) = d.spreads.get(c.spread) else { return false };
        let reaches = |it: &designcraft_doc::Item, dx: f64| {
            let b = it.bounds();
            designcraft_geom::Rect::new(b.x0 + dx, b.y0, b.x1 + dx, b.y1).intersect(c.reach).area() > 0.0
        };
        let mut seen = std::collections::HashSet::new();
        let own = sp.items.iter().take(c.items).any(|it| reaches(it, 0.0) && item_overrides(d, it, 0, &mut seen) > 0);
        own || (0..sp.pages.len()).any(|pi| {
            d.shown_parent_items(SpreadRef::Doc(c.spread), pi)
                .iter()
                .any(|shown| reaches(shown.item, shown.dx) && item_overrides(d, shown.item, 0, &mut seen) > 0)
        })
    })
}

fn graphic_chosen(g: &designcraft_doc::Graphic) -> bool {
    g.layer_options.as_deref().is_some_and(designcraft_doc::GraphicLayerOptions::has_visibility_overrides)
}

fn item_overrides(
    d: &designcraft_doc::Document,
    it: &designcraft_doc::Item,
    depth: usize,
    seen: &mut std::collections::HashSet<designcraft_doc::StoryId>,
) -> usize {
    if it.hidden || it.nonprinting || depth > MAX_OVERRIDE_DEPTH {
        return 0;
    }
    let own = usize::from(it.graphic().is_some_and(graphic_chosen));
    let inside: usize = it.children().iter().map(|child| item_overrides(d, child, depth + 1, seen)).sum();
    let text = it.text_frame().map_or(0, |frame| {
        if !seen.insert(frame.story) {
            return 0;
        }
        d.story(frame.story).map_or(0, |st| story_overrides(d, st, depth + 1, seen))
    });
    own + inside + text
}

fn story_overrides(
    d: &designcraft_doc::Document,
    st: &designcraft_doc::Story,
    depth: usize,
    seen: &mut std::collections::HashSet<designcraft_doc::StoryId>,
) -> usize {
    if depth > MAX_OVERRIDE_DEPTH {
        return 0;
    }
    let anchored: usize = st.objects.iter().map(|o| item_overrides(d, &o.item, depth + 1, seen)).sum();
    let cells: usize = st
        .tables
        .values()
        .flat_map(|t| &t.cells)
        .map(|c| usize::from(c.graphic.as_ref().is_some_and(graphic_chosen)) + story_overrides(d, &c.text, depth + 1, seen))
        .sum();
    let notes: usize = st.notes.iter().chain(&st.endnotes).map(|n| story_overrides(d, &n.text, depth + 1, seen)).sum();
    anchored + cells + notes
}

const MAX_OVERRIDE_DEPTH: usize = 64;

/// The resolution PDF/X-1a is flattened at when `flatten` asks for none.
pub(crate) const X1A_FLATTEN_PPI: f64 = 300.0;

/// The print PDF of `opts`' pages: the transparency flattener with the settings `flatten_with`
/// (if any), placed PDFs with hidden layers and soft effects as images, the PDF boxes of placed
/// graphics, the PDF itself and its transparency blend space. Export PDF and File › Print add
/// their view options to it ([`pdf_export`]); Separations Preview separates it as it is.
pub(crate) fn print_pdf(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    opts: &PdfOptions,
    flatten_with: Option<&FlattenerSettings>,
) -> Result<designcraft_pdf::ExportReport> {
    // Before anything is rendered: text in a flattened region or an effects image is black too.
    if let Some((doc, cache, opts)) = designcraft_pdf::text_as_black(d, cache, opts) {
        return print_pdf(&doc, &cache, &opts, flatten_with);
    }
    // Before anything looks at which objects print.
    if opts.scope != Default::default() {
        let scoped = opts.scope.document(d);
        return print_pdf(&scoped, cache, &PdfOptions { scope: Default::default(), ..opts.clone() }, flatten_with);
    }
    // Before the passes below draw any graphic into an image.
    let placeholders = opts.placeholder_graphics.then(|| d.with_placeholder_graphics());
    let d = placeholders.as_ref().unwrap_or(d);
    // PDF/X-1a: craft-prepress flattens the PDF in its inks, at the settings' resolution.
    let x1a = opts.standard == Standard::PdfX1a;
    let ppi = flatten_with.map(crate::flattener::renderer_ppi);
    let mut opts = opts.clone();
    if x1a {
        opts.flatten_dpi = ppi.unwrap_or(X1A_FLATTEN_PPI) as f32;
    }
    let flattened = if x1a { None } else { ppi.map(|ppi| flatten(d, cache, ppi)) };
    // A spread whose parent items have transparency becomes a picture of each page, which holds nothing beside the page.
    let whole = |ppi: f64| designcraft_pdf::sheet_spreads(d, &opts).into_iter().any(|si| crate::flattener::plan_spread(d, si, ppi).whole);
    let slug_lost = !x1a && opts.slug != designcraft_pdf::Slug::Off && ppi.is_some_and(whole);
    let covered: &[super::flatten::Covered] = flattened.as_ref().map_or(&[], |f| &f.2);
    let base: &designcraft_doc::Document = flattened.as_ref().map_or(d, |f| &f.0);
    let (layered, layer_count) = if opts.standard == Standard::PdfA2b { rasterize_layered(base)? } else { (None, 0) };
    let base2: &designcraft_doc::Document = layered.as_ref().unwrap_or(base);
    let shadows = if x1a || opts.ink_shadows { shadow_masks(base2, cache, f64::from(opts.flatten_dpi)) } else { Default::default() };
    let (fx_doc, fx_count) = rasterize_effects(base2, cache, &shadows, opts.placed_compression.as_ref());
    let interactive_fx = interactive_effects_kept(base2, &shadows);
    let undecodable = if fx_count > 0 { undecodable_in_effects(base2, &shadows) } else { Vec::new() };
    opts.shadows = std::sync::Arc::new(shadows);
    let opts = &opts;
    let doc: &designcraft_doc::Document = fx_doc.as_ref().unwrap_or(base2);
    let boxed = crate::cmd::interchange::with_pdf_boxes(doc);
    let doc: &designcraft_doc::Document = &boxed;
    let mut r = designcraft_pdf::export_pdf_with_report(doc, cache, opts).map_err(|e| EngineError::Other(e.to_string()))?;
    // Flattening and effect rasterization replace placements (and drop their layer choice), so
    // warn when the exported document has fewer placements with one than the source. A flattened
    // image also shows what it covers at the PDF's default layers, even where the copy keeps the
    // placement under it. Placed PDFs still drawn as vectors apply their choice or warn themselves.
    if (layer_overrides(d) > layer_overrides(doc) || flattened_overrides(d, covered))
        && !r.warnings.iter().any(|w| w == designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING)
    {
        r.warnings.push(designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING.into());
    }
    if slug_lost {
        r.warnings.push("What lies in the slug area is left out on spreads that the transparency flattener turned into pictures".into());
    }
    // Transparency Blend Space: the page group of pages with transparency. CMYK print output
    // gets its CMYK page groups from the writer.
    let spreads = designcraft_pdf::sheet_spreads(doc, opts);
    let blended: Vec<bool> = spreads.iter().map(|si| doc.spreads.get(*si).is_some_and(|sp| sp.items.iter().any(|it| transparent(it)))).collect();
    if !designcraft_pdf::print_color(doc, opts) && blended.iter().any(|b| *b) {
        // An RGB export (PDF/A, sRGB Output) blends in RGB whatever the document's blend space.
        let cmyk = doc.settings.blend_space == designcraft_doc::BlendSpace::Cmyk && !designcraft_pdf::rgb_output(opts);
        match designcraft_pdf::add_blend_space(&r.bytes, &blended, cmyk) {
            Some(b) => r.bytes = b,
            None => r.warnings.push("the transparency blend space couldn't be set".into()),
        }
    }
    if fx_count > 0 {
        let images = format!("{fx_count} object(s) with soft effects (shadows, glows, feathers, bevels) exported as images");
        r.of_settings.push(images.clone());
        r.warnings.push(images);
        if opts.ink_shadows {
            let spots = "Spot inks in the images of soft effects print as process colours, and nothing in them overprints";
            r.of_settings.push(spots.into());
            r.warnings.push(spots.into());
        }
    }
    if interactive_fx > 0 {
        r.warnings.push(format!("{interactive_fx} object(s) with buttons or form fields exported without their soft effects"));
    }
    for name in undecodable {
        let w = format!("image `{name}` could not be decoded and was skipped");
        if !r.warnings.contains(&w) {
            r.warnings.push(w);
        }
    }
    if layer_count > 0 {
        let images = format!("{layer_count} placed PDF(s) with hidden layers exported as images");
        r.of_settings.push(images.clone());
        r.warnings.push(images);
    }
    if let Some((_, n, _)) = &flattened
        && *n > 0
    {
        let flattened = format!("transparency flattened: {n} region(s) rasterised");
        r.of_settings.push(flattened.clone());
        r.warnings.push(flattened);
    }
    Ok(r)
}

/// What `file.exportPdf` refuses in `p` for the active document before it writes anything: its
/// page range (in `pageNumbering`) and options, read as the command reads them. The Export PDF
/// dialog says it before asking where to save.
pub fn check_export_pdf(s: &Session, p: &Value) -> Result<()> {
    let p = super::settings::effective_params(s, "file.exportPdf", designcraft_doc::OutputKind::PdfExport, p)?;
    visible_options(&s.doc()?.doc, &p).map(drop)
}

/// The PDF that File › Export PDF writes for `p`, with its warnings: the print PDF
/// ([`print_pdf`]) with its view options, timings and transitions. File › Print prints it.
pub(crate) fn pdf_export(s: &Session, p: &Value) -> Result<designcraft_pdf::ExportReport> {
    pdf_report(s, &s.doc()?.doc, &s.cache, p)
}

/// [`pdf_export`] of `doc`: `file.package` writes its PDF of the packaged copy with it. The saved
/// flattener presets `p` may name are `s`'s.
pub(crate) fn pdf_report(
    s: &Session,
    doc: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    p: &Value,
) -> Result<designcraft_pdf::ExportReport> {
    pdf_report_with(s, doc, cache, p, |_| {})
}

/// [`pdf_report`] with `adjust` applied to the options read from `p`: what File › Print sets that
/// Export PDF has no key for.
pub(crate) fn pdf_report_with(
    s: &Session,
    doc: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    p: &Value,
    adjust: impl FnOnce(&mut PdfOptions),
) -> Result<designcraft_pdf::ExportReport> {
    let (mut opts, _) = visible_options(doc, p)?;
    adjust(&mut opts);
    let flatten_with = flatten_settings(s, "file.exportPdf", p)?;
    pdf_flattened_with(doc, cache, p, &opts, flatten_with.as_ref())
}

/// The PDF of `doc`, one the app made itself, as Export PDF writes it for `p`, which names no flattener preset.
pub(crate) fn pdf_of_own(doc: &designcraft_doc::Document, cache: &designcraft_compose::Cache, p: &Value) -> Result<designcraft_pdf::ExportReport> {
    let (opts, _) = visible_options(doc, p)?;
    pdf_flattened_with(doc, cache, p, &opts, None)
}

/// The PDF of `doc` with the options `opts` read from `p`, flattened with `flatten_with`, and `p`'s view options.
fn pdf_flattened_with(
    doc: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    p: &Value,
    opts: &PdfOptions,
    flatten_with: Option<&FlattenerSettings>,
) -> Result<designcraft_pdf::ExportReport> {
    let (cat, dest) = view_options("file.exportPdf", p)?;
    let mut r = print_pdf(doc, cache, opts, flatten_with)?;
    if let Some(unapplied) = crate::flattener::unapplied(p.get("flatten")) {
        r.of_settings.push(unapplied.into());
        r.warnings.push(unapplied.into());
    }
    let spreads = designcraft_pdf::sheet_spreads(doc, opts);
    let mut cat = cat;
    if let Some(dest) = dest
        && let Some(first) = designcraft_pdf::first_page_ref(&r.bytes)
    {
        cat.push_str(&format!("/OpenAction[{first} 0 R{dest}]"));
    }
    if !cat.is_empty() {
        match designcraft_pdf::add_catalog_entries(&r.bytes, &cat) {
            Some(b) => r.bytes = b,
            None => r.warnings.push("the PDF view options couldn't be set".into()),
        }
    }
    // Flip pages every N seconds (presentation).
    if let Some(secs) = p.get("advanceSeconds").and_then(Value::as_f64).filter(|s| *s > 0.0) {
        let dur: Vec<Option<String>> = (0..spreads.len()).map(|_| Some(format!("/Dur {secs:.2}"))).collect();
        match designcraft_pdf::add_page_entries(&r.bytes, &dur) {
            Some(b) => r.bytes = b,
            None => r.warnings.push("page timings couldn't be set".into()),
        }
    }
    // Page transitions (each spread's first page holds them).
    let trans: Vec<Option<designcraft_doc::PageTransition>> =
        spreads.into_iter().map(|si| doc.spreads.get(si).and_then(|sp| sp.pages.first()).and_then(|pg| pg.transition)).collect();
    if trans.iter().any(Option::is_some) {
        match designcraft_pdf::add_transitions(&r.bytes, &trans) {
            Some(b) => r.bytes = b,
            None => r.warnings.push("page transitions couldn't be added to this PDF".into()),
        }
    }
    Ok(r)
}

/// The catalog entries of the interactive view options in `p` (page mode and layout) and the
/// destination the first page opens at (`view`); unknown values are refused.
fn view_options(id: &str, p: &Value) -> Result<(String, Option<&'static str>)> {
    let mut cat = String::new();
    if p.get("fullScreen").and_then(Value::as_bool) == Some(true) {
        cat.push_str("/PageMode/FullScreen");
    } else if p.get("bookmarksPanel").and_then(Value::as_bool) == Some(true) {
        cat.push_str("/PageMode/UseOutlines");
    }
    match str_param(p, "pageLayout") {
        Some("single") => cat.push_str("/PageLayout/SinglePage"),
        Some("continuous") => cat.push_str("/PageLayout/OneColumn"),
        Some("twoUp") => cat.push_str("/PageLayout/TwoPageLeft"),
        Some("twoUpCover") => cat.push_str("/PageLayout/TwoPageRight"),
        Some("twoUpContinuous") => cat.push_str("/PageLayout/TwoColumnRight"),
        Some(o) => return Err(bad(id, format!("unknown pageLayout `{o}`"))),
        None => {}
    }
    // The first page opens with this view (pages are objects in order, so refer by index 0).
    let dest = match str_param(p, "view") {
        None => None,
        Some("fitPage") => Some("/Fit"),
        Some("fitWidth") => Some("/FitH null"),
        Some("actual") => Some("/XYZ null null 1"),
        Some(o) => return Err(bad(id, format!("unknown view `{o}` (fitPage, fitWidth, actual)"))),
    };
    Ok((cat, dest))
}

/// Refuses PDF options `p` that [`pdf_report`] would refuse for a document of `pages` pages,
/// without exporting: `file.package` checks them before it writes anything. A refusal names command `id`.
pub(crate) fn check_pdf_options(s: &Session, id: &str, p: &Value, pages: usize) -> Result<()> {
    options_for(id, p, pages)?;
    flatten_settings(s, id, p)?;
    view_options(id, p)?;
    Ok(())
}

#[cfg(test)]
mod tagged_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn tagged_pdf_has_structure_and_alt_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello"})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 320, 200, 420]})).unwrap();
        s.execute("object.altText", &json!({"text": "A plain box", "ids": [r["id"]]})).unwrap();
        let pdf = |s: &mut Session, tagged: bool| {
            let b64 = s.execute("file.exportPdf", &json!({"tagged": tagged})).unwrap()["base64"].as_str().unwrap().to_string();
            String::from_utf8_lossy(&crate::cmd::file::base64_decode(&b64)).into_owned()
        };
        let t = pdf(&mut s, true);
        assert!(t.contains("/StructTreeRoot") && t.contains("/Figure") && t.contains("A plain box"), "tagged");
        assert!(t.contains("/P") && t.contains("/MarkInfo"));
        assert!(!pdf(&mut s, false).contains("/StructTreeRoot"));
    }
}

#[cfg(test)]
mod variable_font_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn variable_font_instance_exports_to_pdf() {
        let Ok(data) = std::fs::read("/System/Library/Fonts/Supplemental/Skia.ttf") else {
            return;
        };
        designcraft_fonts::FontDb::global().add_font(data);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Variable"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 8})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "Skia", "fontStyle": "Black"})).unwrap();
        let out = s.execute("file.exportPdf", &json!({})).unwrap();
        assert!(out["bytes"].as_u64().unwrap() > 1000);
        let fonts = s.execute("font.list", &json!({})).unwrap();
        assert!(fonts.to_string().contains("Black"), "{fonts}");
    }
}

#[cfg(test)]
mod placed_pdf_print_tests {
    use serde_json::json;

    use crate::Session;
    use crate::cmd::{base64_decode, base64_encode};

    /// A one-page PDF 1.7 with a black box, as VectorCraft writes a logo.
    fn logo() -> Vec<u8> {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 100, "height": 50})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 90, 40]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        base64_decode(r["base64"].as_str().unwrap())
    }

    fn page_with(pdf: &[u8]) -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"base64": base64_encode(pdf), "name": "logo.pdf", "x": 72, "y": 72})).unwrap();
        s
    }

    /// A placed PDF 1.7 failed the PDF/X-4 (PDF 1.6) export with
    /// "PDF writer error: Pdf(PdfDocument(PdfDocumentRepr { .. }), VersionMismatch(Pdf17), None)".
    #[test]
    fn pdf_17_placed_in_pdfx4() {
        let logo = logo();
        assert!(logo.starts_with(b"%PDF-1.7"));
        let mut s = page_with(&logo);
        let r = s.execute("file.exportPdf", &json!({"standard": "x4"})).unwrap();
        assert!(r["warnings"].to_string().contains("logo.pdf: a PDF 1.7 placed in a PDF 1.6 file"), "{}", r["warnings"]);
        assert!(base64_decode(r["base64"].as_str().unwrap()).starts_with(b"%PDF-1.6"));
        // PDF 2.0 can't simply be relabelled: the export fails and names the file.
        let mut v20 = logo.clone();
        v20[5..8].copy_from_slice(b"2.0");
        let mut s = page_with(&v20);
        let e = s.execute("file.exportPdf", &json!({"standard": "x4"})).unwrap_err().to_string();
        assert!(e.contains("logo.pdf is PDF 2.0") && e.contains("PDF 1.6"), "{e}");
    }

    /// A one-page PDF with a black box whose catalog says `/Version /1.7`, as TCPDF writes it.
    fn catalog_v17(header: &str) -> Vec<u8> {
        let content = "0 0 0 1 k 0 0 200 200 re f";
        let mut pdf = format!("{header}\n").into_bytes();
        let mut offsets = Vec::new();
        for body in [
            "<</Type/Catalog/Pages 2 0 R/Version /1.7>>".to_owned(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<<>>>>".to_owned(),
            format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
        ] {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", offsets.len()).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f\r\n");
        for offset in offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<</Size 5/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        pdf
    }

    /// A placed PDF whose catalog `/Version /1.7` overrides its header failed the PDF/X-4 export
    /// with "logo.pdf is PDF 1.7", though a 1.7 header alone is relabelled (#907).
    #[test]
    fn catalog_version_17_placed_in_pdfx4() {
        for header in ["%PDF-1.7", "%PDF-1.4"] {
            let pdf = catalog_v17(header);
            assert_eq!(hayro_syntax::Pdf::new(pdf.clone()).unwrap().version(), hayro_syntax::PdfVersion::Pdf17);
            let mut s = page_with(&pdf);
            let r = s.execute("file.exportPdf", &json!({"standard": "x4"})).unwrap_or_else(|e| panic!("{header}: {e}"));
            assert!(r["warnings"].to_string().contains("logo.pdf: a PDF 1.7 placed in a PDF 1.6 file"), "{}", r["warnings"]);
            let out = base64_decode(r["base64"].as_str().unwrap());
            assert!(out.starts_with(b"%PDF-1.6"));
            assert_eq!(hayro_syntax::Pdf::new(out).unwrap().version(), hayro_syntax::PdfVersion::Pdf16);
        }
    }
}

#[cfg(test)]
mod print_group_tests {
    use serde_json::json;

    use crate::Session;
    use crate::cmd::{base64_decode, base64_encode};

    /// A one-page PDF 1.7 with a black box, as VectorCraft writes a logo.
    fn logo() -> Vec<u8> {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 100, "height": 50})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 90, 40]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        base64_decode(r["base64"].as_str().unwrap())
    }

    fn page_with(pdf: &[u8]) -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"base64": base64_encode(pdf), "name": "logo.pdf", "x": 72, "y": 72})).unwrap();
        s
    }

    /// RGB exports (Output into sRGB, PDF/A) blend in RGB, also in a document that blends in CMYK.
    #[test]
    fn rgb_exports_blend_in_rgb() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("edit.transparencyBlendSpace", &json!({"space": "cmyk"})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 90, 40]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        s.execute("object.opacity", &json!({"opacity": 0.5})).unwrap();
        let groups = |s: &mut Session, p: serde_json::Value| {
            let r = s.execute("file.exportPdf", &p).unwrap();
            let t = String::from_utf8_lossy(&base64_decode(r["base64"].as_str().unwrap())).into_owned();
            (t.contains("/S/Transparency/CS/DeviceCMYK"), t.contains("/S/Transparency/CS/DeviceRGB"))
        };
        assert!(groups(&mut s, json!({})).0, "print output blends in CMYK");
        let srgb = json!({"output": {"conversion": "destination", "destination": designcraft_color::cms::SRGB}});
        assert_eq!(groups(&mut s, srgb), (false, true), "sRGB: (CMYK group, RGB group)");
        assert_eq!(groups(&mut s, json!({"standard": "a2b"})), (false, true), "PDF/A: (CMYK group, RGB group)");
    }

    /// A placed PDF's transparency group blends in CMYK in a print document and in RGB in a
    /// screen one.
    #[test]
    fn print_transparency_groups_blend_in_cmyk() {
        let mut s = page_with(&logo());
        let text = |s: &mut Session| {
            let r = s.execute("file.exportPdf", &json!({"compressImages": false})).unwrap();
            String::from_utf8_lossy(&base64_decode(r["base64"].as_str().unwrap())).into_owned()
        };
        let t = text(&mut s);
        // The placed page's group inherits the page group, which blends in CMYK.
        assert!(t.contains("/Group<</Type/Group/S/Transparency/I true>>"), "placed page group without a blending space");
        assert!(t.contains("/Group<</Type/Group/S/Transparency/CS/DeviceCMYK>>"), "CMYK page group");
        assert!(!t.contains("DeviceRGB"), "no RGB left");
        assert!(!designcraft_pdf::has_rgb_groups(t.as_bytes()));
        // The file still reads, with the same page.
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        let bytes = base64_decode(r["base64"].as_str().unwrap());
        assert_eq!(hayro_syntax::Pdf::new(bytes).unwrap().pages().len(), 1);
        // An RGB blend space keeps RGB groups.
        s.execute("edit.transparencyBlendSpace", &json!({"space": "rgb"})).unwrap();
        let t = text(&mut s);
        assert!(t.contains("/CS/DeviceRGB") && designcraft_pdf::has_rgb_groups(t.as_bytes()));
    }
}

#[cfg(test)]
mod page_list_tests {
    use serde_json::{Value, json};

    use crate::Session;

    fn doc(pages: u64) -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200, "pages": pages, "facingPages": false, "margins": 0})).unwrap();
        s
    }

    /// The same selection written two ways exported different files: `"2,2"` is one page, because
    /// the range reader keeps the first of a repeat, while `[2, 2]` was two copies of page 2.
    /// The list says which pages to export, not how many times.
    #[test]
    fn a_page_named_twice_is_exported_once_either_way() {
        let mut s = doc(4);
        for (pages, want) in [
            (json!("2,2"), 1),
            (json!([2, 2]), 1),
            (json!([2, 2, 2]), 1),
            (json!("2-2,2"), 1),
            (json!([1, 2, 1]), 2),
            (json!("1,2,1"), 2),
            (json!([4, 1]), 2),
            (json!("4,1"), 2),
            (json!("all"), 4),
        ] {
            let r = s.execute("file.exportPdf", &json!({"pages": pages.clone()})).unwrap();
            assert_eq!(r["pages"].as_u64(), Some(want), "pdf {pages}");
            let r = s.execute("file.exportPptx", &json!({"pages": pages.clone()})).unwrap();
            assert_eq!(r["slides"].as_u64(), Some(want), "pptx {pages}");
        }
        // The two forms now agree byte for byte, and the pages come out in the document's order
        // whichever order the list names them in (which is how the export already behaved).
        // A fixed creation time: exports a second apart would differ in their dates.
        let mut file = |pages: Value| {
            let r = s.execute("file.exportPdf", &json!({"pages": pages, "created": 0})).unwrap();
            r["base64"].as_str().unwrap_or_default().to_string()
        };
        assert_eq!(file(json!([4, 1])), file(json!("4,1")), "the array and the string agree");
        assert_eq!(file(json!([4, 1])), file(json!([1, 4])), "pages 1 and 4, in the document's order");
        assert_eq!(file(json!([2, 2])), file(json!("2")), "a repeat is the single page");
        // A page that does not exist is still refused, and an empty list still exports nothing.
        assert!(s.execute("file.exportPdf", &json!({"pages": [5]})).is_err());
        assert!(s.execute("file.exportPdf", &json!({"pages": []})).is_err());
    }
}

#[cfg(test)]
mod overset_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn clipped_glyph_at_sheet_edge_still_warns() {
        for bleed in [false, true] {
            for edge in 0..4 {
                for (offset, visible) in [(-2.0, true), (1.0, false)] {
                    let x = 300.0 + if bleed { 24.0 } else { 0.0 } + offset;
                    let (mut s, id) = edge_story(x);
                    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                    let frame = d.item_mut(id).unwrap();
                    let turn = f64::from(edge) * std::f64::consts::FRAC_PI_2;
                    frame.xf = designcraft_geom::Affine::rotate_about(turn, (150.0, 150.0)) * frame.xf;
                    let warnings = edge_story_warnings(&mut s, bleed, "none");
                    assert_eq!(edge_story_is_reported(&warnings), visible, "edge {edge}, bleed {bleed}, offset {offset}: {warnings:?}");
                }
            }
        }
    }

    #[test]
    fn widget_replaces_the_frames_overset_text() {
        for kind in ["signature", "textField", "checkBox", "comboBox", "listBox"] {
            let (mut s, id) = edge_story(20.0);
            s.execute("form.set", &json!({"ids":[id.0],"name":"Field","kind":kind})).unwrap();
            let warnings = edge_story_warnings(&mut s, false, "none");
            assert!(!edge_story_is_reported(&warnings), "{kind}: {warnings:?}");
            let archival = edge_story_warnings(&mut s, false, "a2b");
            assert!(edge_story_is_reported(&archival), "{kind} in PDF/A: {archival:?}");
        }
    }

    fn edge_story(x: f64) -> (Session, designcraft_doc::ItemId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width":300,"height":300,"pages":1,"facingPages":false,"margins":0,"bleed":24})).unwrap();
        let text = "Independent alpha bravo charlie delta echo ".repeat(20);
        let frame = s.execute("frame.create", &json!({"rect":[x,20,x+100.0,42],"content":"text","text":text})).unwrap();
        (s, designcraft_doc::ItemId(frame["id"].as_u64().unwrap()))
    }

    fn edge_story_warnings(s: &mut Session, bleed: bool, standard: &str) -> Vec<String> {
        let warnings = |result: serde_json::Value| -> Vec<String> { serde_json::from_value(result["warnings"].clone()).unwrap() };
        let export = warnings(s.execute("file.exportPdf", &json!({"bleed":bleed,"standard":standard})).unwrap());
        let print = s.execute("file.print", &json!({"dryRun":true,"bleed":bleed,"standard":standard})).unwrap();
        // Print also says what its own settings do (that DesignCraft converts the colours), which
        // Export PDF has no line for.
        let setting: Vec<String> = serde_json::from_value(print["settingWarnings"].clone()).unwrap();
        let mut print = warnings(print);
        print.retain(|w| export.contains(w) || !setting.contains(w));
        assert_eq!(export, print);
        export
    }

    fn edge_story_is_reported(warnings: &[String]) -> bool {
        warnings.iter().any(|w| w.starts_with("page 1:") && w.contains("do not fit"))
    }

    /// A page-based export leaves out the text its frames have no room for, and said nothing
    /// about it: an imported 58-page form lost whole sentences — a data-consent clause, a
    /// statutory rule, the last row of two tables — with `warnings` empty while preflight
    /// reported 19 overset stories (#1465).
    #[test]
    fn an_export_warns_about_the_text_the_pages_had_no_room_for() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        let frame = s.execute("frame.create", &json!({"rect": [20, 20, 280, 60], "content": "text", "text": text})).unwrap();
        let (id, sid) = (frame["id"].as_u64().unwrap(), frame["story"].clone());

        // What preflight says about the same frame, for the warning to agree with.
        let issues = s.execute("preflight.run", &json!({})).unwrap();
        let overset = issues["issues"].as_array().unwrap().iter().find(|i| i["kind"] == "overset").expect("preflight reports it").clone();
        assert_eq!(overset["message"], "Overset text: 76 characters");

        for command in ["file.exportPdf", "file.exportPptx"] {
            let r = s.execute(command, &json!({})).unwrap();
            let warnings = r["warnings"].as_array().expect("warnings").clone();
            let about: Vec<&str> = warnings.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).collect();
            assert_eq!(about.len(), 1, "{command}: {warnings:?}");
            let w = about[0];
            assert!(w.contains("page 1"), "{command}: the page it is on: {w}");
            assert!(w.contains("76 character"), "{command}: the count preflight gives: {w}");
            assert!(w.contains(&format!("frame {id}")), "{command}: the frame: {w}");
        }

        // The pages being exported are the ones reported on: page 2 has no overset frame.
        let r = s.execute("file.exportPdf", &json!({"pages": [2]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");

        // A reflowable export carries the whole story, so it has nothing to report.
        let r = s.execute("file.exportHtml", &json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert!(r["text"].as_str().unwrap().contains("must not vanish"), "the HTML has the text the PDF left out");

        // `overset` is the index where the text stops fitting; `oversetChars` is how much is left,
        // which is the number preflight reports. The two were read as the same thing.
        let story = s.execute("story.get", &json!({"story": sid})).unwrap();
        assert_eq!(story["overset"], json!(68), "{story}");
        assert_eq!(story["oversetChars"], json!(76), "{story}");

        // A frame the text fits: nothing about its pages is reported.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 1, "facingPages": false, "margins": 0})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [20, 20, 280, 180], "content": "text", "text": "Short."})).unwrap();
        for command in ["file.exportPdf", "file.exportPptx"] {
            // Nothing overflows here, so nothing should be reported *about the pages*. The PPTX
            // export also says that fonts are not embedded (they are opt-in, as PowerPoint's own
            // default), which is a separate note: keep this assertion to the page reports.
            let r = s.execute(command, &json!({})).unwrap();
            let about: Vec<&serde_json::Value> =
                r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().is_some_and(|w| w.contains("not in the export"))).collect();
            assert!(about.is_empty(), "{command}: {r}");
        }
        let story = s.execute("story.get", &json!({"story": frame["story"].clone()})).unwrap();
        assert!(story["overset"].is_null() && story["oversetChars"].is_null(), "{story}");
    }

    /// A sheet draws its spread's items without asking which page each one sits on, so a frame
    /// straddling two pages is drawn, in part, on both. Choosing the page by the frame's centre
    /// alone meant a frame centred on a page the export leaves out had its warning dropped while
    /// the part on an exported page went into the file (#1493 review).
    #[test]
    fn an_export_warns_about_a_frame_that_only_crosses_into_one_of_its_pages() {
        let mut s = Session::new();
        // Facing pages, so pages 2 and 3 are one spread and a frame can straddle their boundary.
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 4, "facingPages": true, "margins": 0})).unwrap();
        let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        // Spread 1 is pages 2-3; its page 2 runs x 0..300 and page 3 runs x 300..600. The frame
        // is centred on page 3 and reaches back over the boundary into page 2.
        let frame = json!({"spread": 1, "rect": [260, 20, 420, 60], "content": "text", "text": text});
        let id = s.execute("frame.create", &frame).unwrap()["id"].as_u64().unwrap();

        let about = |s: &mut Session, pages: serde_json::Value| {
            let params = if pages.is_null() { json!({}) } else { json!({"pages": pages}) };
            let r = s.execute("file.exportPdf", &params).unwrap();
            let ws = r["warnings"].as_array().cloned().unwrap_or_default();
            ws.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_owned).collect::<Vec<_>>()
        };

        // The whole document: reported once, at the page the frame is centred on.
        let all = about(&mut s, serde_json::Value::Null);
        assert_eq!(all.len(), 1, "{all:?}");
        assert!(all[0].contains("page 3") && all[0].contains(&format!("frame {id}")), "{}", all[0]);

        // Exporting page 3 alone: the centre page, reported as before.
        let three = about(&mut s, json!([3]));
        assert_eq!(three.len(), 1, "{three:?}");
        assert!(three[0].contains("page 3"), "{}", three[0]);

        // Exporting page 2 alone: the frame's centre is on page 3, which is not in the export --
        // but part of the frame is drawn on page 2, so it is still reported, and the page named is
        // one the export has.
        let two = about(&mut s, json!([2]));
        assert_eq!(two.len(), 1, "a frame crossing into page 2 is reported: {two:?}");
        assert!(two[0].contains("page 2"), "and the page it names is an exported one: {}", two[0]);
        assert!(two[0].contains(&format!("frame {id}")), "{}", two[0]);

        // A page the frame does not reach at all: nothing to say.
        assert_eq!(about(&mut s, json!([4])), Vec::<String>::new());
    }

    /// `overset` indexes `text` in UTF-8 bytes, not characters: a client that slices a JavaScript
    /// string at it cuts the wrong place once the text is not ASCII (noted in review).
    #[test]
    fn overset_is_a_byte_offset_into_the_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 1, "facingPages": false, "margins": 0})).unwrap();
        // Accented letters are two bytes each, so the byte offset runs ahead of the character index.
        let text = "Réservé à l'évaluation détaillée des éléments.\nCette phrase dépasse le cadre et n'est pas dans le PDF exporté du tout.";
        let frame = s.execute("frame.create", &json!({"rect": [20, 20, 280, 40], "content": "text", "text": text})).unwrap();
        let story = s.execute("story.get", &json!({"story": frame["story"].clone()})).unwrap();
        let at = story["overset"].as_u64().expect("it oversets") as usize;
        assert!(text.is_char_boundary(at), "a byte offset that splits no character: {at}");
        assert!(at > text[..at].chars().count(), "ahead of the character index: {at} bytes, {} characters", text[..at].chars().count());
        // And `oversetChars` counts characters, which is why the two numbers differ.
        assert_eq!(story["oversetChars"], json!(text[at..].chars().count()), "{story}");
    }

    /// A parent page's frame is composed once per page that shows it: its page number marker is
    /// that page's, so the same frame fits on page 1 and oversets on page 10 -- and a parent page
    /// no exported page uses puts nothing in the file to be missing. Composing it once with no
    /// page reported neither: every selection got the same unpaged warning (noted in review).
    #[test]
    fn a_parent_frame_is_checked_on_the_pages_that_show_it() {
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| w.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_string).collect())
                .unwrap_or_default()
        };

        // A parent page that only page 1 uses.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": null})).unwrap();
        let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        let frame = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 60], "content": "text", "text": text}))
            .unwrap();
        let id = frame["id"].as_u64().unwrap();

        let w = about(&s.execute("file.exportPdf", &json!({"pages": [1]})).unwrap());
        assert_eq!(w.len(), 1, "page 1 shows the parent: {w:?}");
        assert!(w[0].contains("page 1") && w[0].contains(&format!("frame {id}")) && w[0].contains("76 character"), "{}", w[0]);

        // Page 2 has no parent, so nothing of that frame is in its export to be missing.
        let r = s.execute("file.exportPdf", &json!({"pages": [2]})).unwrap();
        assert!(about(&r).is_empty(), "page 2 does not use the parent: {r}");

        // Page-dependent text: the marker is one digit up to page 9 and two from page 10, and the
        // wider line no longer fits. 112 pt is the width where that is the only difference.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 12, "facingPages": false, "margins": 0})).unwrap();
        let text = format!("Continued on page {}", designcraft_doc::story::PAGE_NUMBER);
        s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 132, 36], "content": "text", "text": text}))
            .unwrap();

        for page in [1, 9] {
            let r = s.execute("file.exportPdf", &json!({"pages": [page]})).unwrap();
            assert!(about(&r).is_empty(), "page {page} fits one digit: {r}");
        }
        let w = about(&s.execute("file.exportPdf", &json!({"pages": [10]})).unwrap());
        assert_eq!(w.len(), 1, "two digits do not fit: {w:?}");
        assert!(w[0].contains("page 10"), "{}", w[0]);

        // The whole document: one line naming every page it happens on, not one line per page.
        let w = about(&s.execute("file.exportPdf", &json!({})).unwrap());
        assert_eq!(w.len(), 1, "one line for the story: {w:?}");
        assert!(w[0].starts_with("pages 10, 11, 12:"), "{}", w[0]);
    }

    /// A page that hides its parent's items, or overrides the frame, does not draw the frame, so
    /// its text is not missing from that page's export: only the pages that draw it are named
    /// (review of the print warnings).
    #[test]
    fn a_parent_frame_is_not_reported_on_a_page_that_does_not_draw_it() {
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| w.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_string).collect())
                .unwrap_or_default()
        };
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 4, "facingPages": false, "margins": 0})).unwrap();
        let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        let frame = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 60], "content": "text", "text": text}))
            .unwrap();
        let id = frame["id"].as_u64().unwrap();
        let w = about(&s.execute("file.exportPdf", &json!({})).unwrap());
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("pages 1, 2, 3, 4:"), "all four draw it: {}", w[0]);

        {
            let d = &mut std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            // Page 2 hides its parent's items; page 3 overrides the frame.
            std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0].show_parent_items = false;
            std::sync::Arc::make_mut(&mut d.spreads[2]).pages[0].overridden.push(designcraft_doc::ItemId(id));
        }
        let w = about(&s.execute("file.exportPdf", &json!({})).unwrap());
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("pages 1, 4:") && w[0].contains(&format!("frame {id}")), "only pages 1 and 4 draw it: {}", w[0]);
        // Print says the same.
        let w = about(&s.execute("file.print", &json!({"dryRun": true})).unwrap());
        assert!(w.len() == 1 && w[0].starts_with("pages 1, 4:"), "{w:?}");

        // Pages 2 and 3 alone draw nothing of it.
        let r = s.execute("file.exportPdf", &json!({"pages": [2, 3]})).unwrap();
        assert!(about(&r).is_empty(), "{r}");
        let r = s.execute("file.print", &json!({"dryRun": true, "pages": "2-3"})).unwrap();
        assert!(about(&r).is_empty(), "{r}");
    }

    /// The PDF leaves out a nonprinting or hidden frame, a group around it that is, an inactive
    /// state of a multi-state object, and every item on a layer that is hidden or not printed. A
    /// frame like that has no text to be missing from the export, on a parent page as anywhere
    /// else (review of the print warnings).
    #[test]
    fn a_parent_frame_the_pdf_leaves_out_is_not_reported() {
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| w.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_string).collect())
                .unwrap_or_default()
        };
        let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        let parent = json!({"kind": "parent", "index": 0});
        type Change = fn(&mut designcraft_doc::Document, designcraft_doc::ItemId, designcraft_doc::ItemId);
        let cases: [(&str, Change); 8] = [
            ("nothing changed", |_, _, _| {}),
            ("a nonprinting frame", |d, frame, _| d.item_mut(frame).unwrap().nonprinting = true),
            ("a hidden frame", |d, frame, _| d.item_mut(frame).unwrap().hidden = true),
            ("a nonprinting group", |d, _, group| d.item_mut(group).unwrap().nonprinting = true),
            ("a hidden group", |d, _, group| d.item_mut(group).unwrap().hidden = true),
            ("an inactive state", |d, frame, group| {
                let it = d.item_mut(group).unwrap();
                let at = it.children().iter().position(|c| c.id == frame).unwrap();
                it.states = vec!["a".into(), "b".into()];
                it.active_state = 1 - at;
            }),
            ("a layer that is not printed", |d, _, _| d.layers[0].printable = false),
            ("a hidden layer", |d, _, _| d.layers[0].visible = false),
        ];
        let mut wrong = Vec::new();
        for (what, change) in cases {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
            let frame =
                s.execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 60], "content": "text", "text": text})).unwrap()["id"]
                    .as_u64()
                    .unwrap();
            let other = s.execute("frame.create", &json!({"spread": parent, "rect": [20, 100, 280, 140], "content": "unassigned"})).unwrap()["id"]
                .as_u64()
                .unwrap();
            let group = s.execute("object.group", &json!({"ids": [frame, other]})).unwrap()["id"].as_u64().unwrap();
            let (frame, group) = (designcraft_doc::ItemId(frame), designcraft_doc::ItemId(group));
            change(std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc), frame, group);
            let drawn = what == "nothing changed";
            for (params, dry) in [
                (json!({}), json!({"dryRun": true})),
                (json!({"pages": [1]}), json!({"dryRun": true, "pages": "1"})),
                (json!({"pages": [2]}), json!({"dryRun": true, "pages": "2"})),
            ] {
                let exported = about(&s.execute("file.exportPdf", &params).unwrap());
                let printed = about(&s.execute("file.print", &dry).unwrap());
                assert_eq!(exported, printed, "{what} {params}: Print and Export PDF agree");
                if exported.is_empty() == drawn {
                    wrong.push(format!("{what} {params}: {exported:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A story threaded through two parent frames loses its overset text from the PDF when only one
    /// frame of the thread is drawn too: the text after the drawn frame goes nowhere. The page is
    /// named when any frame of the thread is drawn on it, not just the last (review of the print
    /// warnings).
    #[test]
    fn a_threaded_parent_story_is_reported_on_the_pages_that_draw_any_frame_of_it() {
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| w.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_string).collect())
                .unwrap_or_default()
        };
        let text = "First line is visible.\nSecond paragraph does not fit anywhere: this sentence carries the legal notice and must not vanish from the PDF without a warning. ".repeat(4);
        type Change = fn(&mut designcraft_doc::Document, designcraft_doc::ItemId, designcraft_doc::ItemId);
        let cases: [(&str, Change, bool); 6] = [
            ("both drawn", |_, _, _| {}, true),
            ("the last frame nonprinting", |d, _, b| d.item_mut(b).unwrap().nonprinting = true, true),
            ("the last frame hidden", |d, _, b| d.item_mut(b).unwrap().hidden = true, true),
            ("the first frame nonprinting", |d, a, _| d.item_mut(a).unwrap().nonprinting = true, true),
            (
                "both nonprinting",
                |d, a, b| {
                    d.item_mut(a).unwrap().nonprinting = true;
                    d.item_mut(b).unwrap().nonprinting = true;
                },
                false,
            ),
            ("page 2 hides the parent's items", |d, _, _| std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0].show_parent_items = false, true),
        ];
        for (what, change, any) in cases {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 3, "facingPages": false, "margins": 0})).unwrap();
            let parent = json!({"kind": "parent", "index": 0});
            let a = s.execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 50], "content": "text", "text": text})).unwrap()["id"]
                .as_u64()
                .unwrap();
            let b = s.execute("frame.create", &json!({"spread": parent, "rect": [20, 100, 280, 130], "content": "text"})).unwrap()["id"]
                .as_u64()
                .unwrap();
            s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
            change(std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc), designcraft_doc::ItemId(a), designcraft_doc::ItemId(b));
            let hides = what.starts_with("page 2");
            for (params, dry, pages) in [
                (json!({}), json!({"dryRun": true}), vec![1, 2, 3]),
                (json!({"pages": [1]}), json!({"dryRun": true, "pages": "1"}), vec![1]),
                (json!({"pages": [2]}), json!({"dryRun": true, "pages": "2"}), vec![2]),
                (json!({"pages": [3]}), json!({"dryRun": true, "pages": "3"}), vec![3]),
            ] {
                let exported = about(&s.execute("file.exportPdf", &params).unwrap());
                let printed = about(&s.execute("file.print", &dry).unwrap());
                assert_eq!(exported, printed, "{what} {params}: Print and Export PDF agree");
                let named: Vec<usize> = pages.into_iter().filter(|p| !(hides && *p == 2)).collect();
                if !any || named.is_empty() {
                    assert!(exported.is_empty(), "{what} {params}: nothing of the story is drawn: {exported:?}");
                } else {
                    assert_eq!(exported.len(), 1, "{what} {params}: {exported:?}");
                    let line = exported[0].split(':').next().unwrap();
                    let want = format!(
                        "page{} {}",
                        if named.len() > 1 { "s" } else { "" },
                        named.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
                    );
                    assert_eq!(line, want, "{what} {params}: {exported:?}");
                }
            }
        }
    }

    /// A frame in a group on a facing parent page is shown by the pages that show the page the
    /// group's centre is on, as the renderer picks them, and drawn where it lands once moved onto
    /// such a page: a frame on the left half of a right-hand parent page falls on the left-hand
    /// page of the spread. The PDF has its text on that page only. The first version of this test
    /// expected "pages 1, 3" and passed; pdftotext on the exported file showed the text on page 2
    /// alone (review of the print warnings).
    #[test]
    fn a_parent_group_across_the_gutter_is_reported_on_the_pages_that_draw_it() {
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| w.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_string).collect())
                .unwrap_or_default()
        };
        // The first line has a character the font lacks, so the missing-glyph check has a frame to
        // name too; the second paragraph does not fit, so the overset check has one.
        let text = "First line is visible \u{939}\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        // (what the case is, wide shape grouped with the frame, expected naming for all pages, 1, 2, 3, 4)
        let cases: [(&str, bool, [Option<&str>; 5]); 2] = [
            // The group is centred on the right parent page, so pages 1 and 3 show it; its frame is
            // on the left half, which is page 2's area for page 3 and off the sheet for page 1.
            ("group centred right, frame on the left half", true, [Some("page 2"), None, Some("page 2"), None, None]),
            // Alone, the frame is on the left parent page: pages 2 and 4 show it, on themselves.
            ("frame alone on the left page", false, [Some("pages 2, 4"), None, Some("page 2"), None, Some("page 4")]),
        ];
        for (what, grouped, want) in cases {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 4, "facingPages": true, "margins": 0})).unwrap();
            let (left, right) = {
                let pages = &s.doc().unwrap().doc.parents[0].pages;
                (pages[0].x, pages[1].x)
            };
            let parent = json!({"kind": "parent", "index": 0});
            let frame = s
                .execute("frame.create", &json!({"spread": parent, "rect": [left + 20.0, 20, left + 120.0, 50], "content": "text", "text": text}))
                .unwrap()["id"]
                .as_u64()
                .unwrap();
            if grouped {
                let shape = s
                    .execute("frame.create", &json!({"spread": parent, "rect": [right + 10.0, 100, right + 290.0, 130], "content": "unassigned"}))
                    .unwrap()["id"]
                    .as_u64()
                    .unwrap();
                s.execute("object.group", &json!({"ids": [frame, shape]})).unwrap();
            }
            for (i, (params, dry)) in [
                (json!({}), json!({"dryRun": true})),
                (json!({"pages": [1]}), json!({"dryRun": true, "pages": "1"})),
                (json!({"pages": [2]}), json!({"dryRun": true, "pages": "2"})),
                (json!({"pages": [3]}), json!({"dryRun": true, "pages": "3"})),
                (json!({"pages": [4]}), json!({"dryRun": true, "pages": "4"})),
            ]
            .into_iter()
            .enumerate()
            {
                let exported = about(&s.execute("file.exportPdf", &params).unwrap());
                let printed = about(&s.execute("file.print", &dry).unwrap());
                assert_eq!(exported, printed, "{what} {params}: Print and Export PDF agree");
                let named: Vec<&str> = exported.iter().map(|w| w.split(':').next().unwrap()).collect();
                assert_eq!(named, want[i].into_iter().collect::<Vec<_>>(), "{what} {params}: {exported:?}");
                let glyphs = |r: &serde_json::Value| -> Vec<String> {
                    r["warnings"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|w| w.as_str())
                        .filter(|w| w.contains("missing-glyph"))
                        .map(|w| w.split(':').next().unwrap().to_string())
                        .collect()
                };
                assert_eq!(
                    glyphs(&s.execute("file.exportPdf", &params).unwrap()),
                    want[i].into_iter().map(str::to_string).collect::<Vec<_>>(),
                    "{what} {params}: missing glyph"
                );
            }
        }
    }

    /// A thread of frames on document pages, one to a page, whose text overflows the last one. The
    /// PDF has what the frames it draws hold, so the text that does not fit is lost wherever a
    /// frame of the thread is hidden or nonprinting, the last one included (a frame the PDF skips
    /// takes its share of the text with it). Only a thread none of whose frames is drawn has
    /// nothing of the story in the file. The named page must itself carry text from the thread.
    #[test]
    fn a_thread_on_document_pages_is_reported_while_any_of_its_frames_is_drawn() {
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| {
                    w.iter()
                        .filter_map(|w| w.as_str())
                        .filter(|w| w.contains("not in the export"))
                        .map(|w| w.split(':').next().unwrap().to_string())
                        .collect()
                })
                .unwrap_or_default()
        };
        let text = "A sentence that has to go somewhere in the PDF and does not fit the frames it was given. ".repeat(40);
        // (frames in the thread, which ones are hidden (h) or nonprinting (n), is the story still in the file)
        let cases: [(usize, &str, bool); 11] = [
            (2, "..", true),
            (2, ".h", true),
            (2, ".n", true),
            (2, "h.", true),
            (2, "hh", false),
            (2, "nn", false),
            (3, "...", true),
            (3, "..h", true),
            (3, "..n", true),
            (3, ".h.", true),
            (3, "nnh", false),
        ];
        for (n, mask, drawn) in cases {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 3, "facingPages": false, "margins": 0})).unwrap();
            let mut frames = vec![];
            for page in 0..n {
                let mut params = json!({"spread": page, "rect": [20, 20, 280, 50], "content": "text"});
                if page == 0 {
                    params["text"] = json!(text);
                }
                frames.push(s.execute("frame.create", &params).unwrap()["id"].as_u64().unwrap());
            }
            for w in frames.windows(2) {
                s.execute("text.thread", &json!({"from": w[0], "to": w[1]})).unwrap();
            }
            {
                let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                for (id, c) in frames.iter().zip(mask.chars()) {
                    let it = d.item_mut(designcraft_doc::ItemId(*id)).unwrap();
                    it.hidden = c == 'h';
                    it.nonprinting = c == 'n';
                }
            }
            let want_on = |pages: &[usize]| {
                // All frames fit lines. Only the last drawn one carries the overflow,
                // even when a selection ends earlier in the thread.
                let last = mask.rfind('.')? + 1;
                pages.contains(&last).then(|| format!("page {last}"))
            };
            let mut cases = vec![(json!({}), json!({"dryRun": true}), want_on(&(1..=n).collect::<Vec<_>>()))];
            assert_eq!(cases[0].2.is_some(), drawn, "{mask}");
            for pages in [vec![n], vec![1], vec![n - 1, n]] {
                let want = want_on(&pages);
                let dry = json!({"dryRun": true, "pages": pages.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")});
                cases.push((json!({"pages": pages}), dry, want));
            }
            for (params, dry, want) in cases {
                let exported = about(&s.execute("file.exportPdf", &params).unwrap());
                let printed = about(&s.execute("file.print", &dry).unwrap());
                assert_eq!(exported, printed, "{n} frames {mask} {params}: Print and Export PDF agree");
                assert_eq!(exported, want.into_iter().collect::<Vec<_>>(), "{n} frames {mask} {params}");
            }
        }
    }

    #[test]
    fn a_document_frame_below_the_sheet_does_not_name_the_sheet() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 1, "margins": 0})).unwrap();
        let text = "This frame carries more text than its lines can hold. ".repeat(20);
        for (y, visible) in [(240, false), (20, true)] {
            s.execute("frame.create", &json!({"rect": [20, y, 150, y + 30], "content": "text", "text": text})).unwrap();
            let export = s.execute("file.exportPdf", &json!({})).unwrap();
            let print = s.execute("file.print", &json!({"dryRun": true})).unwrap();
            assert_eq!(export["warnings"], print["warnings"]);
            let count = export["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("not in the export")).count();
            assert_eq!(count, usize::from(visible), "{}", export["warnings"]);
        }
    }

    /// A sheet draws the items of its spread and keeps what falls inside it on both axes: the page
    /// and, when the export has bleed, the bleed around it. A parent frame wholly above or below
    /// the page puts nothing in the file, and one in the bleed zone does (review of the print
    /// warnings: only the horizontal span was looked at).
    #[test]
    fn a_parent_frame_is_reported_only_where_the_sheet_reaches_it() {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Reach Glyph Helper", &['न', 'म']).unwrap());
        let overflowing = "A sentence that does not fit the frame it is in. ".repeat(40);
        // (frame, bleed set on the document, bleed in the export, pages named)
        let cases: [([i32; 4], u32, bool, &str); 9] = [
            ([20, 20, 280, 180], 0, false, "pages 1, 2"),
            ([20, 250, 280, 290], 0, false, ""),
            ([20, -90, 280, -50], 0, false, ""),
            ([20, 205, 280, 225], 20, false, ""),
            ([20, 205, 280, 225], 20, true, "pages 1, 2"),
            ([-18, 20, -2, 180], 20, true, "pages 1, 2"),
            ([-18, 20, -2, 180], 20, false, ""),
            ([20, 230, 280, 260], 20, true, ""),
            ([20, 190, 280, 215], 0, false, "pages 1, 2"),
        ];
        for (rect, bleed, in_export, named) in cases {
            for glyphs in [false, true] {
                let mut s = Session::new();
                s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0, "bleed": bleed})).unwrap();
                let text = if glyphs { "नमन".to_string() } else { overflowing.clone() };
                s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "text", "text": text})).unwrap();
                let (export, print) = (json!({"bleed": in_export}), json!({"dryRun": true, "bleed": in_export}));
                let pick = |r: &serde_json::Value| -> Vec<String> {
                    let kind = if glyphs { "missing-glyph" } else { "not in the export" };
                    r["warnings"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|w| w.as_str())
                        .filter(|w| w.contains(kind))
                        .map(|w| w.split(':').next().unwrap().to_owned())
                        .collect()
                };
                let (a, b) = (pick(&s.execute("file.exportPdf", &export).unwrap()), pick(&s.execute("file.print", &print).unwrap()));
                assert_eq!(a, b, "{rect:?} bleed {bleed}/{in_export}: Print and Export PDF agree");
                assert_eq!(a, if named.is_empty() { vec![] } else { vec![named.to_string()] }, "{rect:?} bleed {bleed}/{in_export}, glyphs {glyphs}");
            }
        }
    }

    /// A frame anchored in visible text that the PDF skips (nonprinting or hidden, itself or in an
    /// anchored group) has its overset text out of the file with the frame, whatever its host
    /// does. The host is what the line names, so the draw check has to look at the anchored frame
    /// first (review of the print warnings).
    #[test]
    fn an_anchored_frame_the_pdf_skips_is_not_reported_as_overset() {
        let lines = |s: &mut Session| -> Vec<String> {
            let export = s.execute("file.exportPdf", &json!({})).unwrap();
            let print = s.execute("file.print", &json!({"dryRun": true})).unwrap();
            let about = |r: &serde_json::Value| -> Vec<String> {
                r["warnings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|w| w.as_str())
                    .filter(|w| w.contains("not in the export"))
                    .map(str::to_owned)
                    .collect()
            };
            assert_eq!(about(&export), about(&print), "Print and Export PDF agree");
            about(&export)
        };
        let overflowing = "A sentence that does not fit the small frame it was anchored as. ".repeat(10);
        // (what the frame is, how it is skipped, is the overset text in the file)
        for (grouped, skip, in_file) in [
            (false, "", true),
            (false, "nonprinting", false),
            (false, "hidden", false),
            (true, "", true),
            (true, "nonprinting", false),
            (true, "hidden", false),
        ] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 1, "facingPages": false, "margins": 0})).unwrap();
            let host = s.execute("frame.create", &json!({"rect": [20, 20, 280, 100], "content": "text", "text": "Before after."})).unwrap();
            let inner = s.execute("frame.create", &json!({"rect": [20, 120, 80, 140], "content": "text", "text": overflowing})).unwrap()["id"]
                .as_u64()
                .unwrap();
            let anchored = if grouped {
                let shape = s.execute("frame.create", &json!({"rect": [20, 150, 40, 160], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
                s.execute("object.group", &json!({"ids": [inner, shape]})).unwrap()["id"].as_u64().unwrap()
            } else {
                inner
            };
            s.execute("anchored.insert", &json!({"ids": [anchored], "story": host["story"], "pos": 7})).unwrap();
            {
                let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                let story = d.story_mut(designcraft_doc::StoryId(host["story"].as_u64().unwrap())).unwrap();
                for o in &mut story.objects {
                    let item = &mut std::sync::Arc::make_mut(o).item;
                    item.hidden = skip == "hidden";
                    item.nonprinting = skip == "nonprinting";
                }
            }
            let w = lines(&mut s);
            let what = format!("grouped {grouped}, {skip}");
            assert_eq!(w.len(), usize::from(in_file), "{what}: {w:?}");
            if in_file {
                assert!(w[0].starts_with("page 1:") && w[0].contains(&format!("frame {}", host["id"])), "{what}: {}", w[0]);
            }
        }
    }

    /// A spread export puts the whole spread on the sheet, so choosing one page of it exports its
    /// partner too -- and that partner's overset is just as absent from the file. Reporting only
    /// the pages that were named left it unmentioned (noted in review of #1465).
    #[test]
    fn a_spread_export_warns_about_the_pages_it_takes_with_it() {
        let mut s = Session::new();
        // Facing pages: 2 and 3 share a spread, 1 is the cover on its own.
        s.execute("file.new", &json!({"width": 200, "height": 200, "pages": 4, "facingPages": true, "margins": 0})).unwrap();
        let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
        // A frame on page 3, whose text does not fit it. `frame.create` takes a spread and
        // spread coordinates, so page 3's own bounds say where to put it.
        let (si, b) = {
            let d = &s.active().expect("a document").doc;
            let (si, pi) = d.page_loc(2).expect("page 3 is there");
            (si, d.spreads[si].pages[pi].bounds())
        };
        let rect = json!([b.x0 + 20.0, b.y0 + 20.0, b.x0 + 180.0, b.y0 + 60.0]);
        let frame = s.execute("frame.create", &json!({"spread": si, "rect": rect, "content": "text", "text": text})).unwrap();
        let id = frame["id"].as_u64().unwrap();
        let about = |r: &serde_json::Value| -> Vec<String> {
            r["warnings"]
                .as_array()
                .map(|w| w.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not in the export")).map(str::to_string).collect())
                .unwrap_or_default()
        };

        // Page by page, choosing page 2 reports nothing: page 2 holds no overset frame.
        let r = s.execute("file.exportPdf", &json!({"pages": [2]})).unwrap();
        assert!(about(&r).is_empty(), "page 2 alone has nothing to report: {r}");

        // As spreads, choosing page 2 exports page 3 with it, so page 3's overset is reported.
        let r = s.execute("file.exportPdf", &json!({"pages": [2], "spreads": true})).unwrap();
        let w = about(&r);
        assert_eq!(w.len(), 1, "the page that came along is reported too: {r}");
        assert!(w[0].contains("page 3") && w[0].contains(&format!("frame {id}")), "{}", w[0]);

        // And a page on another spread entirely is still not reported.
        let r = s.execute("file.exportPdf", &json!({"pages": [1], "spreads": true})).unwrap();
        assert!(about(&r).is_empty(), "the cover's spread holds no overset frame: {r}");
    }

    /// Plain print exports attach `/DefaultCMYK` without `/OutputIntents`, PDF/X-4 keeps both
    /// cleanly, and PDF/X-1a omits `/DefaultCMYK`.
    #[test]
    fn export_pdf_command_attaches_default_cmyk_according_to_standard() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"intent": "print"})).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 200, 200]})).unwrap();
        s.execute("swatch.create", &json!({"name": "Slate", "color": {"c": 42.5, "m": 17.5, "y": 16.0, "k": 7.1}})).unwrap();
        s.execute("object.fill", &json!({"swatch": "Slate"})).unwrap();

        let export = |s: &mut Session, extra: serde_json::Value| {
            let res = s.execute("file.exportPdf", &extra).unwrap();
            let raw = crate::cmd::base64_decode(res["base64"].as_str().unwrap());
            (raw, res["warnings"].clone())
        };

        let (plain, plain_w) = export(&mut s, json!({"tagged": true}));
        assert_eq!(plain_w, json!([]), "plain export warnings: {plain_w}");
        let plain_text = String::from_utf8_lossy(&plain);
        assert!(plain_text.contains("/DefaultCMYK ["), "plain export must carry /DefaultCMYK");
        assert!(!plain_text.contains("/OutputIntents"), "plain export must not carry /OutputIntents");

        let (x4, x4_w) = export(&mut s, json!({"standard": "x4"}));
        assert_eq!(x4_w, json!([]), "PDF/X-4 warnings: {x4_w}");
        let x4_text = String::from_utf8_lossy(&x4);
        assert!(x4_text.contains("/DefaultCMYK ["), "PDF/X-4 export must carry /DefaultCMYK");
        assert!(x4_text.contains("/OutputIntents"), "PDF/X-4 export must keep /OutputIntents");

        let (x1a, _) = export(&mut s, json!({"standard": "x1a"}));
        let x1a_text = String::from_utf8_lossy(&x1a);
        assert!(!x1a_text.contains("/DefaultCMYK"), "PDF/X-1a must not carry ICCBased DefaultCMYK");
    }
}

#[cfg(test)]
mod missing_glyph_tests {
    use serde_json::json;

    use crate::Session;

    fn boxes(s: &mut Session, params: serde_json::Value) -> Vec<String> {
        let r = s.execute("file.exportPdf", &params).unwrap();
        let ws = r["warnings"].as_array().cloned().unwrap_or_default();
        ws.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("missing-glyph")).map(str::to_owned).collect()
    }

    /// Hindi set in a font with no Devanagari exported as a page of boxes with `warnings` empty,
    /// so a script could not tell anything was wrong; preflight listed the same characters (#3339).
    #[test]
    fn an_export_warns_about_characters_drawn_as_missing_glyph_boxes() {
        // Some font has them, for when fallback fonts are on.
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Export Glyph Helper", &['न', 'म']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        let id =
            s.execute("frame.create", &json!({"rect": [20, 20, 280, 180], "content": "text", "text": "Hello नमन"})).unwrap()["id"].as_u64().unwrap();

        let all = boxes(&mut s, json!({}));
        assert_eq!(all.len(), 1, "{all:?}");
        let w = &all[0];
        assert!(w.contains("page 1") && w.contains(&format!("frame {id}")), "where: {w}");
        assert!(w.contains('न') && w.contains('म') && !w.contains("Hello"), "which characters: {w}");

        // Page 2 has no boxes on it.
        assert!(boxes(&mut s, json!({"pages": [2]})).is_empty());

        // Drawn from a fallback font, they are not boxes.
        s.execute("document.preferences", &json!({"glyphFallback": true})).unwrap();
        assert!(boxes(&mut s, json!({})).is_empty());
    }

    /// A nonprinting frame is not in the PDF, so its boxes aren't either (#3935 review).
    #[test]
    fn a_frame_the_pdf_leaves_out_is_not_reported() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 1, "facingPages": false, "margins": 0})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [20, 20, 280, 180], "content": "text", "text": "नमन"})).unwrap()["id"].clone();
        assert_eq!(boxes(&mut s, json!({})).len(), 1, "drawn, so reported");
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        s.execute("object.attributes", &json!({"nonprinting": true})).unwrap();
        let w = boxes(&mut s, json!({}));
        assert!(w.is_empty(), "nonprinting: not in the PDF: {w:?}");
    }

    /// A frame anchored in text is drawn where its host frame is; `Document::find` has no anchored
    /// frames, so its boxes went unreported (#3935 review).
    #[test]
    fn an_anchored_frame_is_reported_on_its_host_frames_page() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        // Spread 1 is page 2: one page a spread.
        let host = s.execute("frame.create", &json!({"spread": 1, "rect": [20, 20, 280, 180], "content": "text", "text": "Before after."})).unwrap();
        let inner = s.execute("frame.create", &json!({"rect": [20, 20, 120, 60], "content": "text", "text": "नमन"})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": 7})).unwrap();
        let w = boxes(&mut s, json!({}));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("page 2") && w[0].contains(&format!("frame {inner}")), "{}", w[0]);
        assert!(boxes(&mut s, json!({"pages": [1]})).is_empty(), "page 1 has neither frame");
    }

    /// A parent frame's section marker is the section's text on each page that shows it. Checked
    /// once with no page, it was the Latin placeholder, and a Hindi marker went unreported (#3935
    /// review).
    #[test]
    fn a_gutter_spanning_host_does_not_put_its_anchored_glyphs_on_both_sheets() {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Gutter Glyph Helper", &['न']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 4, "facingPages": true, "margins": 0})).unwrap();
        let gutter = s.doc().unwrap().doc.spreads[1].pages[1].x;
        let host = s
            .execute(
                "frame.create",
                &json!({
                    "spread": 1, "rect": [gutter - 150.0, 20, gutter + 280.0, 100], "content": "text", "text": "Before after."
                }),
            )
            .unwrap();
        let inner = s.execute("frame.create", &json!({"rect": [0, 0, 100, 30], "content": "text", "text": "One two three न"})).unwrap();
        s.execute(
            "anchored.insert",
            &json!({
                "ids": [inner["id"]], "story": host["story"], "pos": 7, "position": "custom",
                "xRelative": "textFrame", "yRelative": "anchor", "xOffset": -100, "yOffset": 0,
                "keepWithinColumn": false, "spineRelative": false, "objectPoint": 0, "refPoint": 0
            }),
        )
        .unwrap();
        let left = boxes(&mut s, json!({"pages": [2]}));
        assert_eq!(left.len(), 1, "{left:?}");
        assert!(left[0].starts_with("page 2:") && left[0].contains(&format!("frame {}", inner["id"])), "{left:?}");
        assert!(boxes(&mut s, json!({"pages": [3]})).is_empty());
    }

    #[test]
    fn a_parent_frame_is_checked_with_each_pages_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        let marker = designcraft_doc::story::SECTION_MARKER.to_string();
        s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 60], "content": "text", "text": marker}))
            .unwrap();
        s.execute("layout.section", &json!({"page": 2, "marker": "नमन"})).unwrap();
        let w = boxes(&mut s, json!({}));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("page 2") && !w[0].contains("page 1") && w[0].contains('न'), "only page 2's section is Hindi: {}", w[0]);

        // Page 2 hides its parent's items, so its marker is not in the PDF (#3935 review).
        std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).spreads[1]).pages[0].show_parent_items = false;
        let w = boxes(&mut s, json!({}));
        assert!(w.is_empty(), "{w:?}");
    }

    /// A frame anchored in a parent page's text is drawn on the pages that show that parent
    /// page; its host's position on the parent spread named no page (#3935 review).
    #[test]
    fn a_frame_anchored_on_a_parent_page_is_reported_on_the_pages_that_show_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        let parent = json!({"kind": "parent", "index": 0});
        let host =
            s.execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 180], "content": "text", "text": "Before after."})).unwrap();
        let inner = s.execute("frame.create", &json!({"rect": [20, 20, 120, 60], "content": "text", "text": "नमन"})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": 7})).unwrap();
        let w = boxes(&mut s, json!({}));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("pages 1, 2") && w[0].contains(&format!("frame {inner}")), "{}", w[0]);
    }

    /// A frame anchored in a parent frame's text is drawn with the page context of the page that
    /// shows the parent, so its section marker is that page's text. Checked with no page, it was
    /// the Latin placeholder and page 2's Hindi marker went unreported (review of the print
    /// warnings).
    #[test]
    fn a_frame_anchored_on_a_parent_page_is_checked_with_each_pages_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        let parent = json!({"kind": "parent", "index": 0});
        let host =
            s.execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 180], "content": "text", "text": "Before after."})).unwrap();
        let marker = designcraft_doc::story::SECTION_MARKER.to_string();
        let inner =
            s.execute("frame.create", &json!({"rect": [20, 20, 120, 60], "content": "text", "text": marker})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": 7})).unwrap();
        s.execute("layout.section", &json!({"page": 2, "marker": "नमन"})).unwrap();

        let w = boxes(&mut s, json!({}));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with("page 2:") && w[0].contains(&format!("frame {inner}")) && w[0].contains('न'),
            "only page 2's marker is Hindi: {}",
            w[0]
        );
        let w = boxes(&mut s, json!({"pages": [2]}));
        assert_eq!(w.len(), 1, "page 2 alone: {w:?}");
        assert!(boxes(&mut s, json!({"pages": [1]})).is_empty(), "page 1's marker is Latin");

        // Page 2 hides its parent's items: its marker is not in the PDF.
        std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).spreads[1]).pages[0].show_parent_items = false;
        assert!(boxes(&mut s, json!({})).is_empty());
    }
}

#[cfg(test)]
mod selected_pages_tests {
    use serde_json::{Value, json};

    use crate::Session;

    /// The missing-glyph lines of Export PDF and of Print for the same pages (1-based), which must agree.
    fn boxes(s: &mut Session, pages: Option<&[usize]>, spreads: bool) -> Vec<String> {
        let (mut export, mut print) = (json!({"spreads": spreads}), json!({"dryRun": true, "spreads": spreads}));
        if let Some(p) = pages {
            export["pages"] = json!(p);
            print["pages"] = json!(p.iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
        }
        let lines = |r: &Value| -> Vec<String> {
            r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("missing-glyph")).map(str::to_owned).collect()
        };
        let exported = lines(&s.execute("file.exportPdf", &export).unwrap());
        assert_eq!(exported, lines(&s.execute("file.print", &print).unwrap()), "pages {pages:?}, spreads {spreads}: Print and Export PDF agree");
        exported
    }

    /// A parent frame's Hindi section marker on one page is reported for that page when it is
    /// exported or printed, and not when only other pages are (review of the print warnings).
    #[test]
    fn a_marker_is_reported_only_for_the_pages_chosen() {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Selected Glyph Helper", &['न', 'म']).unwrap());
        let marker = designcraft_doc::story::SECTION_MARKER.to_string();
        let parent = json!({"kind": "parent", "index": 0});
        for (facing, anchored) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 4, "facingPages": facing, "margins": 0})).unwrap();
            let host = s
                .execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 180], "content": "text", "text": if anchored { "Before after.".to_string() } else { format!("Before {marker}") }}))
                .unwrap();
            let shown = if anchored {
                let inner = s.execute("frame.create", &json!({"rect": [20, 20, 120, 60], "content": "text", "text": marker})).unwrap()["id"]
                    .as_u64()
                    .unwrap();
                s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": 7})).unwrap();
                inner
            } else {
                host["id"].as_u64().unwrap()
            };
            // The frame is on the parent's left page, so a facing document shows it on pages 2 and 4.
            s.execute("layout.section", &json!({"page": 2, "marker": "नमन"})).unwrap();
            s.execute("layout.section", &json!({"page": 3, "marker": "x"})).unwrap();
            let named = |s: &mut Session, pages: Option<&[usize]>, spreads: bool| -> Vec<String> {
                boxes(s, pages, spreads).iter().map(|w| w.split(':').next().unwrap().to_owned()).collect()
            };
            let what = format!("facing {facing}, anchored {anchored}, frame {shown}");
            assert_eq!(named(&mut s, None, false), ["page 2"], "{what}: all pages");
            assert_eq!(named(&mut s, Some(&[2]), false), ["page 2"], "{what}: page 2");
            assert_eq!(named(&mut s, Some(&[1, 2]), false), ["page 2"], "{what}: pages 1 and 2");
            for page in [1, 3, 4] {
                assert!(boxes(&mut s, Some(&[page]), false).is_empty(), "{what}: page {page} alone");
            }
            // Whole spreads go onto a sheet: with facing pages page 3 brings page 2 along.
            assert_eq!(named(&mut s, Some(&[3]), true), if facing { vec!["page 2"] } else { vec![] }, "{what}: page 3 as a spread");
            assert!(boxes(&mut s, Some(&[1]), true).is_empty(), "{what}: page 1 as a spread");
        }
    }
}

#[cfg(test)]
mod anchored_in_parent_tests {
    use serde_json::json;

    use crate::Session;

    fn boxes(s: &mut Session, params: serde_json::Value) -> Vec<String> {
        let r = s.execute("file.exportPdf", &params).unwrap();
        let ws = r["warnings"].as_array().cloned().unwrap_or_default();
        ws.iter().filter_map(|w| w.as_str()).filter(|w| w.contains("missing-glyph")).map(str::to_owned).collect()
    }

    /// A frame anchored in a parent frame is drawn on the pages whose copy of the host places it.
    /// Page 2's long section marker pushes the anchor out of the host, so page 2 draws no inner
    /// frame and its boxes are not in the file (review of the print warnings).
    #[test]
    fn an_anchored_frame_the_hosts_page_does_not_place_is_not_reported_on_that_page() {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Anchor Glyph Helper", &['न', 'म']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 3, "facingPages": false, "margins": 0})).unwrap();
        let marker = designcraft_doc::story::SECTION_MARKER.to_string();
        let text = format!("{marker} end");
        let host = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 44], "content": "text", "text": text}))
            .unwrap();
        let inner = s.execute("frame.create", &json!({"rect": [20, 20, 60, 38], "content": "text", "text": "नमन"})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": marker.len() + 1})).unwrap();
        // The host is one line high. Section 2 (pages 2 and 3) has a marker so long that the anchor
        // is pushed to a second line, which the host has no room for.
        s.execute("layout.section", &json!({"page": 2, "marker": "word ".repeat(300)})).unwrap();
        s.execute("layout.section", &json!({"page": 3, "marker": "x"})).unwrap();

        // The fixture: the host's copy for page 2 has no room for the anchor, the others do.
        let placed = |s: &Session, page: usize| {
            let sid = designcraft_doc::StoryId(host["story"].as_u64().unwrap());
            s.cache.get(&s.doc().unwrap().doc, sid, Some(page)).frames.iter().map(|f| f.objects.len()).sum::<usize>()
        };
        assert_eq!([placed(&s, 0), placed(&s, 1), placed(&s, 2)], [1, 0, 1], "pages that place the anchor");
        let w = boxes(&mut s, json!({}));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("pages 1, 3:") && w[0].contains(&format!("frame {inner}")), "pages 1 and 3 place it, page 2 does not: {}", w[0]);
        assert!(boxes(&mut s, json!({"pages": [2]})).is_empty(), "page 2 draws no inner frame");
        let print = s.execute("file.print", &json!({"dryRun": true, "pages": "2"})).unwrap();
        assert!(!print["warnings"].to_string().contains("missing-glyph"), "{print}");
    }

    /// The same host the other way round: page 1's long marker pushes the anchor out of the host,
    /// pages 2 and 3 place it. The PDF draws the inner frame on those, so its boxes are in the file
    /// and are reported for them, when they are chosen alone too (review of the print warnings:
    /// the walk that finds the frames the PDF draws looked at the first page's copy of the host only).
    #[test]
    fn an_anchored_frame_only_a_later_page_places_is_reported_on_that_page() {
        designcraft_fonts::FontDb::global()
            .add_font(designcraft_fonts::testing::font_with("DC Test Later Anchor Glyph Helper", &['न', 'म']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 3, "facingPages": false, "margins": 0})).unwrap();
        let marker = designcraft_doc::story::SECTION_MARKER.to_string();
        let host = s
            .execute(
                "frame.create",
                &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 44], "content": "text", "text": format!("{marker} end")}),
            )
            .unwrap();
        let inner = s.execute("frame.create", &json!({"rect": [20, 20, 60, 38], "content": "text", "text": "नमन"})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": marker.len() + 1})).unwrap();
        // The host is one line high. Section 1 (page 1) has a marker so long that the anchor is
        // pushed to a second line, which the host has no room for; sections 2 and 3 are short.
        s.execute("layout.section", &json!({"page": 1, "marker": "word ".repeat(300)})).unwrap();
        s.execute("layout.section", &json!({"page": 2, "marker": "x"})).unwrap();
        let placed = |s: &Session, page: usize| {
            let sid = designcraft_doc::StoryId(host["story"].as_u64().unwrap());
            s.cache.get(&s.doc().unwrap().doc, sid, Some(page)).frames.iter().map(|f| f.objects.len()).sum::<usize>()
        };
        assert_eq!([placed(&s, 0), placed(&s, 1), placed(&s, 2)], [0, 1, 1], "pages that place the anchor");
        let w = boxes(&mut s, json!({}));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("pages 2, 3:") && w[0].contains(&format!("frame {inner}")), "pages 2 and 3 place it, page 1 does not: {}", w[0]);
        for (pages, named) in [("2", Some("page 2:")), ("3", Some("page 3:")), ("1", None)] {
            let list = pages.parse::<usize>().unwrap();
            let w = boxes(&mut s, json!({"pages": [list]}));
            assert_eq!(w.first().map(|w| w.split(':').next().unwrap().to_owned() + ":"), named.map(str::to_owned), "page {pages} alone: {w:?}");
            let print = s.execute("file.print", &json!({"dryRun": true, "pages": pages})).unwrap();
            assert_eq!(print["warnings"].to_string().contains("missing-glyph"), named.is_some(), "Print, page {pages}: {print}");
        }
    }

    /// A host with many inline frames is not searched for each of them when none has anything to
    /// report, and when all have, once per host composition rather than once per frame: the work
    /// is linear in the host's objects.
    #[test]
    fn anchored_frames_in_one_host_are_not_searched_for_one_by_one() {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Anchor Glyph Helper", &['न', 'म']).unwrap());
        // Fewer than the warnings an export lists before it cuts the list short.
        const N: usize = 150;
        let build = |text: &str| {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 300, "height": 2000, "pages": 1, "facingPages": false, "margins": 0})).unwrap();
            let host = s.execute("frame.create", &json!({"rect": [20, 20, 280, 1980], "content": "text", "text": "x".repeat(N)})).unwrap();
            for i in 0..N {
                let inner =
                    s.execute("frame.create", &json!({"rect": [0, 0, 30, 20], "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap();
                s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": i})).unwrap();
            }
            s
        };
        let visited = |s: &mut Session| {
            crate::cmd::preflight::HOST_OBJECTS_VISITED.with(|n| n.set(0));
            s.execute("file.exportPdf", &json!({})).unwrap();
            crate::cmd::preflight::HOST_OBJECTS_VISITED.with(|n| n.get())
        };
        let mut clean = build("ab");
        let r = clean.execute("file.exportPdf", &json!({})).unwrap();
        assert!(r["warnings"].as_array().unwrap().is_empty(), "the inner frames fit: {}", r["warnings"]);
        assert_eq!(visited(&mut clean), 0, "nothing is missing: the host is not searched at all");
        let mut missing = build("नमन");
        assert_eq!(boxes(&mut missing, json!({})).len(), N, "every inner frame has boxes");
        let n = visited(&mut missing);
        assert!(n <= 4 * N, "{n} objects looked at for {N} anchored frames");
    }
}

#[cfg(test)]
mod capped_tests {
    use super::{MAX_WARNINGS, capped, capped_keeping};

    #[test]
    fn the_line_after_the_cap_counts_what_is_left_in_the_singular_or_plural() {
        let list = |n: usize| (0..n).map(|i| format!("w{i}")).collect::<Vec<_>>();
        assert_eq!(capped(list(MAX_WARNINGS)), list(MAX_WARNINGS), "at the cap nothing is added");
        for (extra, line) in [(1, "and 1 more warning"), (2, "and 2 more warnings")] {
            let out = capped(list(MAX_WARNINGS + extra));
            assert_eq!(out.len(), MAX_WARNINGS + 1);
            assert_eq!(out[..MAX_WARNINGS], list(MAX_WARNINGS));
            assert_eq!(out[MAX_WARNINGS], line);
        }
    }

    /// Print's setting lines are found by the dialog in both of its lists, so the cap leaves them in.
    #[test]
    fn a_kept_line_is_never_cut_and_does_not_count_towards_the_cap() {
        let list = |n: usize| (0..n).map(|i| format!("w{i}")).collect::<Vec<_>>();
        let setting = vec!["setting".to_string()];
        let mut all = list(MAX_WARNINGS + 1);
        all.push(setting[0].clone());
        let out = capped_keeping(all, &setting);
        assert_eq!(out[..MAX_WARNINGS], list(MAX_WARNINGS));
        assert_eq!(out[MAX_WARNINGS..], ["setting", "and 1 more warning"]);
    }
}

#[cfg(test)]
mod compression_option_tests {
    use designcraft_pdf::{CompressionSettings, Downsample, ImageCodec, JpegQuality, MonoCodec};
    use serde_json::json;

    use super::options;

    /// `compression` per class through craft-pdf's model: a threshold of 1.5 × the target when
    /// only the target is given; bad values are errors that name their key.
    #[test]
    fn compression_parameter() {
        let o = options(&json!({}), 1).unwrap();
        assert_eq!(o.compression, CompressionSettings::default());
        assert!(o.compress, "content streams are compressed by default");
        let o = options(
            &json!({"compression": {
                "color": {"downsample": "bicubic", "ppi": 300, "abovePpi": 450, "compression": "jpeg", "quality": "high"},
                "gray": {"downsample": "average", "ppi": 150, "compression": "jpeg", "quality": "medium"},
                "mono": {"downsample": "subsample", "ppi": 1200, "abovePpi": 1800, "compression": "zip"},
                "compressText": false
            }}),
            1,
        )
        .unwrap();
        let c = &o.compression;
        assert_eq!((c.color.downsample, c.color.compression, c.color.quality), (Downsample::Bicubic, ImageCodec::Jpeg, JpegQuality::High));
        assert!(c.color.above_ppi > c.color.ppi);
        assert_eq!((c.gray.downsample, c.gray.quality), (Downsample::Average, JpegQuality::Medium));
        assert_eq!(c.gray.above_ppi, c.gray.ppi * 1.5, "no threshold: 1.5 × the target");
        assert_eq!((c.mono.downsample, c.mono.compression), (Downsample::Subsample, MonoCodec::Zip));
        assert!(!o.compress, "compressText: false leaves content streams uncompressed");
        // A null is a setting left out.
        let o = options(&json!({"compression": {"color": {"quality": null}, "gray": null}}), 1).unwrap();
        assert_eq!(o.compression, CompressionSettings::default());
        for (bad, key) in [
            (json!({"color": {"quality": "best"}}), "compression.color.quality"),
            (json!({"color": {"quality": 90}}), "compression.color.quality"),
            (json!({"color": {"downsample": "lanczos"}}), "compression.color.downsample"),
            (json!({"color": {"ppi": -300}}), "compression.color.ppi"),
            (json!({"gray": {"abovePpi": "450"}}), "compression.gray.abovePpi"),
            (json!({"mono": {"quality": "high"}}), "compression.mono.quality"),
            (json!({"color": {"qualty": "high"}}), "compression.color.qualty"),
            (json!({"color": 300}), "compression.color"),
            (json!({"compressText": "yes"}), "compression.compressText"),
            (json!([]), "compression"),
        ] {
            let e = options(&json!({"compression": bad}), 1).unwrap_err().to_string();
            assert!(e.contains(key), "{bad}: {e}");
        }
    }

    /// Codecs this writer can't produce are refused, naming the setting and what it takes,
    /// rather than written as something else.
    #[test]
    fn compression_refuses_codecs_it_cannot_write() {
        for (bad, key, supported) in [
            (json!({"color": {"compression": "jpeg2000"}}), "compression.color.compression", "jpeg"),
            (json!({"gray": {"compression": "none"}}), "compression.gray.compression", "zip"),
            (json!({"mono": {"compression": "ccittG4"}}), "compression.mono.compression", "zip"),
            (json!({"mono": {"compression": "runLength"}}), "compression.mono.compression", "zip"),
        ] {
            let e = options(&json!({"compression": bad}), 1).unwrap_err().to_string();
            assert!(e.contains(key) && e.contains(supported), "{bad}: {e}");
        }
        // The export refuses them too when the options come from elsewhere.
        let mut compression = CompressionSettings::default();
        compression.mono.compression = MonoCodec::CcittG3;
        let doc = designcraft_doc::Document::new(&designcraft_doc::build::NewDocument::default());
        let opts = designcraft_pdf::PdfOptions { compression, ..Default::default() };
        assert!(designcraft_pdf::export_pdf(&doc, &designcraft_compose::Cache::new(), &opts).is_err());
    }

    /// The legacy `compressImages` makes a class with codec `auto` JPEG; an explicit `zip` stays
    /// lossless, and a named quality is kept.
    #[test]
    fn legacy_compress_images_keeps_an_explicit_zip() {
        let o = options(&json!({"compressImages": true, "compression": {"color": {"compression": "zip"}, "gray": {"quality": "low"}}}), 1).unwrap();
        assert!(o.compress_images);
        assert_eq!(o.compression.color.compression, ImageCodec::Zip, "an explicit zip stays lossless");
        assert_eq!((o.compression.gray.compression, o.compression.gray.quality), (ImageCodec::Jpeg, JpegQuality::Low), "a named quality is kept");
        let o = options(&json!({"compression": {"gray": {"quality": "low"}}}), 1).unwrap();
        assert_eq!(o.compression.gray.compression, ImageCodec::Auto, "without compressImages the codec stays auto");
    }
}

#[cfg(test)]
mod output_option_tests {
    use designcraft_pdf::{ColorConversion, OutputSettings};
    use serde_json::json;

    use super::options;

    fn output(conversion: ColorConversion, destination: &str) -> OutputSettings {
        OutputSettings { conversion, destination: destination.into(), ..Default::default() }
    }

    /// `output`: the conversion by id and a destination the colour settings know; an unknown
    /// destination is an error and nothing is loaded.
    #[test]
    fn output_parameter() {
        assert_eq!(options(&json!({}), 1).unwrap().output, OutputSettings::default());
        let generic = designcraft_color::cms::GENERIC_CMYK;
        let o = options(&json!({"output": {"conversion": "preserveNumbers", "destination": generic}}), 1).unwrap();
        assert_eq!(o.output, output(ColorConversion::PreserveNumbers, generic));
        let o = options(&json!({"output": {"conversion": "destination"}}), 1).unwrap();
        assert_eq!(o.output, output(ColorConversion::Destination, ""));
        // Spaces around a name are not part of it.
        let o = options(&json!({"output": {"conversion": "destination", "destination": format!(" {generic} ")}}), 1).unwrap();
        assert_eq!(o.output.destination, generic);
        let srgb = designcraft_color::cms::SRGB;
        let o = options(&json!({"output": {"conversion": "destination", "destination": srgb}}), 1).unwrap();
        assert_eq!(o.output, output(ColorConversion::Destination, srgb));
        for bad in [
            json!({"destination": "Some CMYK profile that isn't loaded"}),
            json!({"conversion": "rgb"}),
            json!({"conversion": 1}),
            json!({"colorConversion": "destination"}),
            json!({"destination": "/tmp/some.icc"}),
            json!("destination"),
        ] {
            assert!(options(&json!({"output": bad}), 1).is_err(), "{bad}");
        }
    }

    /// Output settings the export doesn't honour are refused, naming the key, unless left at
    /// their defaults.
    #[test]
    fn unhonoured_output_settings_are_refused() {
        let defaults = json!({"conversion": "destination", "profiles": null, "outputIntent": "", "trapped": false});
        assert!(options(&json!({"output": defaults}), 1).is_ok());
        for (key, value) in [
            ("profiles", json!("destination")),
            ("outputIntent", json!("Coated FOGRA39")),
            ("outputCondition", json!("Offset")),
            ("outputConditionId", json!("FOGRA39")),
            ("registry", json!("http://www.color.org")),
            ("trapped", json!(true)),
        ] {
            let e = options(&json!({"output": {key: value}}), 1).unwrap_err().to_string();
            assert!(e.contains(&format!("output.{key}")), "{key}: {e}");
        }
    }
}
