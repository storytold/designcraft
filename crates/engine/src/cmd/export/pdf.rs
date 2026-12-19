use super::flatten::{flatten, rasterize_effects, rasterize_layered, shadow_masks, transparent, undecodable_in_effects};
use super::formats::write_file;
use super::{EngineError, Marks, PdfOptions, Result, Session, Standard, Value, bad, json, str_param};
use designcraft_pdf::{CompressionSettings, ImageCodec, ImageCompression, MonoCompression, OutputSettings};

/// The `pages` parameter: a range string ("1-3,5"), a list or a number of 1-based positions.
pub(crate) fn pages_param(id: &str, p: &Value, page_count: usize) -> Result<Option<Vec<usize>>> {
    Ok(match p.get("pages") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(designcraft_pdf::parse_page_range(s, page_count).map_err(|e| bad(id, e.to_string()))?),
        Some(Value::Array(a)) => {
            let mut v = Vec::new();
            for x in a {
                let n = x
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n >= 1 && *n <= page_count)
                    .ok_or_else(|| bad(id, format!("bad page {x}")))?;
                // A page named twice is one page, as `"2,2"` already is: the list says which
                // pages to export, not how many times. `[2, 2]` exported two copies of page 2
                // while `"2,2"` exported one.
                if !v.contains(&(n - 1)) {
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
fn without_nulls(v: &Value) -> Value {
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

/// The switch `v` named `path`: off when it is left out or null; anything but a boolean is refused.
fn switch(id: &str, path: &str, v: Option<&Value>) -> Result<bool> {
    match v {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| bad(id, format!("bad `{path}`: {v} (true or false)"))),
    }
}

/// The widest bleed an export takes, in points.
const MAX_BLEED: f64 = 1000.0;

/// The `bleed` parameter: whether the export has a bleed, and its own amounts in points (top, bottom, inside, outside)
/// when it doesn't take the document's. `true` is the document's bleed, a number that amount on every side.
fn bleed_param(id: &str, p: &Value) -> Result<(bool, Option<[f64; 4]>)> {
    let refuse = |v: &Value| bad(id, format!("bad `bleed`: {v} (true, points, or [top, bottom, inside, outside] from 0 to {MAX_BLEED})"));
    let amount = |v: &Value| v.as_f64().filter(|v| (0.0..=MAX_BLEED).contains(v));
    match p.get("bleed") {
        None | Some(Value::Null) => Ok((false, None)),
        Some(Value::Bool(on)) => Ok((*on, None)),
        Some(v @ Value::Number(_)) => amount(v).map(|v| (true, Some([v; 4]))).ok_or_else(|| refuse(v)),
        Some(v @ Value::Array(a)) => match a.as_slice() {
            [t, b, i, o] => match (amount(t), amount(b), amount(i), amount(o)) {
                (Some(t), Some(b), Some(i), Some(o)) => Ok((true, Some([t, b, i, o]))),
                _ => Err(refuse(v)),
            },
            _ => Err(refuse(v)),
        },
        Some(v) => Err(refuse(v)),
    }
}

/// The `output.intent` parameter: the rendering intent of this export's conversions into CMYK, `None` for the colour
/// settings'. It is this app's own key beside craft-pdf's Output settings, which have none.
pub(crate) fn intent_param(id: &str, p: &Value) -> Result<Option<designcraft_color::cms::Intent>> {
    match p.get("output").and_then(|o| o.get("intent")) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .and_then(designcraft_color::cms::Intent::parse)
            .map(Some)
            .ok_or_else(|| bad(id, format!("bad `output.intent`: {v} (perceptual, relative, saturation or absolute)"))),
    }
}

/// The `output` parameter (Output), craft-pdf's settings model: `conversion` and `destination`;
/// the other keys are refused unless left at their defaults (see `designcraft_pdf::check_output`).
/// The destination is a CMYK profile the colour settings already know (built in, or loaded with
/// `color.loadProfile`), or sRGB, which writes every colour as RGB and no CMYK profile (placed
/// PDF and SVG content keeps its own colours, and any CMYK profile they need): reading the
/// options loads nothing.
pub(crate) fn output_param(id: &str, p: &Value) -> Result<OutputSettings> {
    let mut v = match p.get("output") {
        None | Some(Value::Null) => return Ok(OutputSettings::default()),
        Some(v @ Value::Object(_)) => without_nulls(v),
        Some(v) => return Err(bad(id, format!("bad `output`: {v} (an object with conversion, destination and intent)"))),
    };
    // Read by `intent_param`.
    if let Value::Object(m) = &mut v {
        m.remove("intent");
    }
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
    let (bleed, bleed_values) = bleed_param(id, p)?;
    let marks = match p.get("marks") {
        Some(Value::Bool(true)) => Marks::ALL,
        Some(Value::Object(m)) => {
            let b = |k: &str| m.get(k).and_then(Value::as_bool).unwrap_or(false);
            Marks {
                crop: b("crop"),
                bleed: b("bleed"),
                page_info: b("pageInfo"),
                registration: switch(id, "marks.registration", m.get("registration"))?,
                color_bars: switch(id, "marks.colorBars", m.get("colorBars"))?,
                weight: m.get("weight").and_then(Value::as_f64).unwrap_or(0.25),
                offset: m.get("offset").and_then(Value::as_f64).unwrap_or(6.0),
            }
        }
        _ => Marks::NONE,
    };
    let standard = match str_param(p, "standard") {
        Some(s) => Standard::parse(s).ok_or_else(|| bad(id, format!("unknown standard `{s}` (none, x4, x1a, a2b)")))?,
        None => Standard::None,
    };
    let created = match p.get("created") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_i64().ok_or_else(|| bad(id, "`created`: Unix seconds, an integer"))?),
    };
    let compress_images = p.get("compressImages").and_then(Value::as_bool).unwrap_or(false);
    let compression = compression_param(id, p, compress_images)?;
    Ok(PdfOptions {
        pages,
        spreads,
        bleed,
        bleed_values,
        slug: switch(id, "slug", p.get("slug"))?,
        marks,
        standard,
        compress_images,
        compress: compression.compress_text,
        compression,
        output: output_param(id, p)?,
        intent: intent_param(id, p)?,
        title: str_param(p, "title").map(str::to_string),
        author: str_param(p, "author").map(str::to_string),
        tagged: p.get("tagged").and_then(Value::as_bool).unwrap_or(false),
        media: p.get("media").and_then(Value::as_bool).unwrap_or(false),
        created,
        ..PdfOptions::default()
    })
}

/// Every page sharing a spread with one of `pages` (0-based), for an export that puts whole
/// spreads on a sheet. The pages come back in document order.
pub(crate) fn with_their_spreads(d: &designcraft_doc::Document, pages: &[usize]) -> Vec<usize> {
    let spreads: std::collections::BTreeSet<usize> = pages.iter().filter_map(|p| d.page_loc(*p)).map(|(si, _)| si).collect();
    if spreads.is_empty() {
        return pages.to_vec();
    }
    (0..d.page_count()).filter(|p| d.page_loc(*p).is_some_and(|(si, _)| spreads.contains(&si))).collect()
}

/// What the pages exported with options `p` lose or draw wrongly, as warnings: the text they have
/// no room for (#1465) and the characters drawn as the font's missing-glyph box (#3339).
///
/// Text the pages have no room for is not in the file: say so, as preflight does. A spread export puts the whole spread on the sheet, so choosing page 2
/// exports page 3 as well and page 3's overset is as absent from the file as page 2's would be.
/// The selection is widened to the spreads it touches before the warnings are collected (noted
/// in review).
pub(crate) fn content_warnings(d: &designcraft_doc::Document, cache: &designcraft_compose::Cache, p: &Value) -> Result<Vec<String>> {
    let pages = warned_pages(d, p)?;
    let mut out = crate::cmd::preflight::overset_warnings_in(d, cache, pages.as_deref());
    // Characters drawn as the font's missing-glyph box are in the file as boxes (#3339).
    out.extend(crate::cmd::preflight::missing_glyph_warnings_in(d, cache, pages.as_deref()));
    Ok(out)
}

/// The pages (0-based) whose problems an export with options `p` warns about, `None` for all:
/// the selection widened to the spreads it touches when the export puts whole spreads on a sheet.
fn warned_pages(d: &designcraft_doc::Document, p: &Value) -> Result<Option<Vec<usize>>> {
    let opts = options(p, d.page_count())?;
    Ok(opts.pages.as_deref().map(|pages| if opts.spreads { with_their_spreads(d, pages) } else { pages.to_vec() }))
}

pub(super) fn export_pdf(s: &mut Session, p: &Value) -> Result<Value> {
    let mut r = pdf_export(s, p)?;
    r.warnings.extend(content_warnings(&s.doc()?.doc, &s.cache, p)?);
    match str_param(p, "path") {
        Some(path) => {
            write_file(path, &r.bytes)?;
            Ok(json!({"path": path, "bytes": r.bytes.len(), "pages": r.pages, "warnings": r.warnings}))
        }
        None => Ok(json!({"base64": crate::cmd::base64_encode(&r.bytes), "bytes": r.bytes.len(), "pages": r.pages, "warnings": r.warnings})),
    }
}

/// Transparency Flattener presets (`flatten`): High / Medium / Low Resolution, or a ppi.
pub(crate) fn flatten_ppi(id: &str, p: &Value) -> Result<Option<f64>> {
    Ok(match p.get("flatten") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::String(s)) if crate::flattener::preset_ppi(s).is_some() => crate::flattener::preset_ppi(s),
        Some(Value::Bool(true)) => Some(300.0),
        Some(v) => Some(v.as_f64().filter(|v| (36.0..=1200.0).contains(v)).ok_or_else(|| bad(id, "`flatten`: high|medium|low or 36–1200 ppi"))?),
    })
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
    g.layer_options.as_ref().is_some_and(designcraft_doc::GraphicLayerOptions::has_visibility_overrides)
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

/// Whether the transparency flattener at `ppi` leaves out something the slug area of spread `si` would show: it draws the
/// spread's pages as images of the pages alone.
fn slug_lost(d: &designcraft_doc::Document, opts: &PdfOptions, si: usize, ppi: f64) -> bool {
    let Some(sp) = d.spreads.get(si).filter(|_| opts.slug) else { return false };
    let Some(slug) = sp.slug_rect(d.settings.slug) else { return false };
    let bleed = if opts.bleed { opts.bleed_values.unwrap_or(d.settings.bleed) } else { [0.0; 4] };
    let inner = sp.bleed_rect(bleed).unwrap_or_else(|| sp.bounds());
    let in_slug = |b: designcraft_geom::Rect| b.intersect(slug).area() > 0.0 && b.union(inner) != inner;
    let own = || {
        sp.items
            .iter()
            .filter(|it| designcraft_pdf::item_exported(it) && d.layer(it.layer).is_some_and(designcraft_pdf::layer_exported))
            .any(|it| in_slug(it.bounds()))
    };
    let parents = || {
        (0..sp.pages.len())
            .flat_map(|pi| designcraft_pdf::shown_parent_items(d, si, pi))
            .any(|(xf, it)| designcraft_pdf::item_exported(it) && in_slug(xf.transform_rect_bbox(it.bounds())))
    };
    (own() || parents()) && crate::flattener::plan_spread(d, si, ppi).whole
}

/// The print PDF of `opts`' pages: the transparency flattener at `ppi` (if any), placed PDFs
/// with hidden layers and soft effects as images, the PDF boxes of placed graphics, the PDF
/// itself and its transparency blend space. Export PDF and File › Print add their view options
/// to it ([`pdf_export`]); Separations Preview separates it as it is.
pub(crate) fn print_pdf(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    opts: &PdfOptions,
    ppi: Option<f64>,
) -> Result<designcraft_pdf::ExportReport> {
    // PDF/X-1a: craft-prepress flattens the PDF in its inks; `ppi` sets its resolution.
    let x1a = opts.standard == Standard::PdfX1a;
    let mut opts = opts.clone();
    if x1a {
        opts.flatten_dpi = ppi.unwrap_or(300.0) as f32;
    }
    let flattened = if x1a { None } else { ppi.map(|ppi| flatten(d, cache, ppi)) };
    let covered: &[super::flatten::Covered] = flattened.as_ref().map_or(&[], |f| &f.2);
    let base: &designcraft_doc::Document = flattened.as_ref().map_or(d, |f| &f.0);
    let (layered, layer_count) = if opts.standard == Standard::PdfA2b { rasterize_layered(base)? } else { (None, 0) };
    let base2: &designcraft_doc::Document = layered.as_ref().unwrap_or(base);
    let shadows = if x1a { shadow_masks(base2, cache, f64::from(opts.flatten_dpi)) } else { Default::default() };
    let (fx_doc, fx_count) = rasterize_effects(base2, cache, &shadows);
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
        r.warnings.push(format!("{fx_count} object(s) with soft effects (shadows, glows, feathers, bevels) exported as images"));
    }
    if let Some(ppi) = ppi.filter(|_| !x1a)
        && let n @ 1.. = designcraft_pdf::sheet_spreads(d, opts).into_iter().filter(|si| slug_lost(d, opts, *si, ppi)).count()
    {
        r.warnings.push(format!("transparency flattened: the slug area of {n} spread(s) was left out (their pages are exported as images)"));
    }
    for name in undecodable {
        let w = format!("image `{name}` could not be decoded and was skipped");
        if !r.warnings.contains(&w) {
            r.warnings.push(w);
        }
    }
    if layer_count > 0 {
        r.warnings.push(format!("{layer_count} placed PDF(s) with hidden layers exported as images"));
    }
    if let Some((_, n, _)) = &flattened
        && *n > 0
    {
        r.warnings.push(format!("transparency flattened: {n} region(s) rasterised"));
    }
    Ok(r)
}

/// The PDF that File › Export PDF writes for `p`, with its warnings: the print PDF
/// ([`print_pdf`]) with its view options, timings and transitions. File › Print prints it.
pub(crate) fn pdf_export(s: &Session, p: &Value) -> Result<designcraft_pdf::ExportReport> {
    pdf_report(&s.doc()?.doc, &s.cache, p)
}

/// [`pdf_export`] of `doc`: `file.package` writes its PDF of the packaged copy with it.
pub(crate) fn pdf_report(doc: &designcraft_doc::Document, cache: &designcraft_compose::Cache, p: &Value) -> Result<designcraft_pdf::ExportReport> {
    let opts = options(p, doc.page_count())?;
    let ppi = flatten_ppi("file.exportPdf", p)?;
    let (cat, dest) = view_options("file.exportPdf", p)?;
    let mut r = print_pdf(doc, cache, &opts, ppi)?;
    let spreads = designcraft_pdf::sheet_spreads(doc, &opts);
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

/// Refuses the options `p` that `file.exportPdf` would refuse for `doc`, without exporting: Export PDF asks before it asks
/// where to save.
pub fn check_export_pdf(doc: &designcraft_doc::Document, p: &Value) -> Result<()> {
    check_pdf_options("file.exportPdf", p, doc.page_count())
}

/// Refuses PDF options `p` that [`pdf_report`] would refuse for a document of `pages` pages,
/// without exporting: `file.package` checks them before it writes anything. A refusal names command `id`.
pub(crate) fn check_pdf_options(id: &str, p: &Value, pages: usize) -> Result<()> {
    options_for(id, p, pages)?;
    flatten_ppi(id, p)?;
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
    /// `parse_page_range` keeps the first of a repeat, while `[2, 2]` was two copies of page 2.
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

    /// `bleed`: the document's, one amount for every side, or four; anything else is refused instead of exporting no bleed.
    #[test]
    fn bleed_parameter() {
        let of = |v| options(&json!({"bleed": v}), 1).map(|o| (o.bleed, o.bleed_values));
        assert_eq!(of(json!(true)).unwrap(), (true, None));
        assert_eq!(of(json!(false)).unwrap(), (false, None));
        assert_eq!(of(json!(9)).unwrap(), (true, Some([9.0; 4])));
        assert_eq!(of(json!([1, 2, 3, 4.5])).unwrap(), (true, Some([1.0, 2.0, 3.0, 4.5])));
        for bad in [json!(-1), json!([1, 2, 3]), json!([1, 2, 3, -4]), json!([1, 2, 3, "4"]), json!(1e9), json!("9"), json!({})] {
            assert!(of(bad.clone()).unwrap_err().to_string().contains("bleed"), "{bad}");
        }
    }

    /// The slug area and the two marks asked for by name take true or false; anything else is refused instead of leaving
    /// them out.
    #[test]
    fn slug_and_named_marks_are_booleans() {
        let o = options(&json!({"slug": true, "marks": {"registration": true, "colorBars": null}}), 1).unwrap();
        assert!(o.slug && o.marks.registration && !o.marks.color_bars);
        for (bad, key) in [
            (json!({"slug": "true"}), "slug"),
            (json!({"marks": {"registration": 1}}), "marks.registration"),
            (json!({"marks": {"colorBars": "yes"}}), "marks.colorBars"),
        ] {
            assert!(options(&bad, 1).unwrap_err().to_string().contains(key), "{bad}");
        }
    }

    /// `output.intent` is read beside craft-pdf's keys, by name; anything else is refused, naming it.
    #[test]
    fn output_intent_parameter() {
        use designcraft_color::cms::Intent;
        let o = options(&json!({"output": {"conversion": "destination", "intent": "perceptual"}}), 1).unwrap();
        assert_eq!((o.intent, o.output), (Some(Intent::Perceptual), output(ColorConversion::Destination, "")));
        assert_eq!(options(&json!({"output": {"intent": null}}), 1).unwrap().intent, None);
        for bad in [json!("vivid"), json!(1), json!({}), json!("")] {
            let e = options(&json!({"output": {"intent": bad}}), 1).unwrap_err().to_string();
            assert!(e.contains("output.intent"), "{bad}: {e}");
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
