//! `file.exportPng` and `file.exportJpeg`: pages or spreads as image files, one file each.

use designcraft_doc::{ItemId, SpreadRef};
use designcraft_geom::Rect;
use designcraft_render::{ImageColor, MAX_PAGE_PIXELS, MAX_SIDE, Renderer};

use super::formats::write_file;
use super::pdf::pages_param;
use super::{Result, Session, Value, bad, json};

const MIN_PPI: f64 = 72.0;
const MAX_PPI: f64 = 1200.0;
const DEFAULT_PPI: f64 = 300.0;
const DEFAULT_QUALITY: u8 = 85;

/// Base64 an export with no `path` returns in all. Every image is held in the response at once,
/// where a path export holds one image at a time and lets go: a text-filled letter page is 5 MiB
/// of base64 as a PNG at 300 ppi and 22 MiB at 1200 ppi (measured), so a long document inline is
/// hundreds of megabytes of process memory. The renderer's own limit is per image and cannot see
/// the total. An export that needs more has a `path`.
const MAX_INLINE_BYTES: usize = 128 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Png,
    Jpeg,
}

/// One image: a page, a spread, the selected objects on a spread, or a custom area on a spread.
struct Target {
    /// The spread rendered.
    spread: SpreadRef,
    /// Spread-space rectangle to render (in points).
    rect: Rect,
    /// Validated output pixel dimensions `(width, height)`.
    pixels: (u32, u32),
    /// Print resolution `(x, y)` in ppi matching `pixels` over `rect`, or `None` when omitted
    /// (for example, outside JPEG's representable density range).
    dpi: Option<(f64, f64)>,
    /// When `Some`, draw only these items (and their descendants).
    only: Option<Vec<ItemId>>,
    /// When `Some`, draw only this anchored object.
    only_anchored: Option<designcraft_doc::AnchoredSel>,
    /// Whether to draw the page paper fill.
    paper: bool,
    /// The document pages it shows (0-based, document order; empty on a parent spread).
    pages: Vec<usize>,
    /// Label used when numbering several files (`3`, `2-3`, `parent-1`).
    label: String,
}

fn page_range_label(pages: &[usize]) -> Option<String> {
    match (pages.first(), pages.last()) {
        (Some(a), Some(b)) if a != b => Some(format!("{}-{}", a + 1, b + 1)),
        (Some(a), _) => Some((a + 1).to_string()),
        _ => None,
    }
}

fn spread_pages(doc: &designcraft_doc::Document, sr: SpreadRef) -> Vec<usize> {
    match sr {
        SpreadRef::Doc(si) => {
            let first = doc.first_page_of_spread(si);
            let n = doc.spreads.get(si).map_or(0, |sp| sp.pages.len());
            (first..first + n).collect()
        }
        SpreadRef::Parent(_) => Vec::new(),
    }
}

fn target_label(sr: SpreadRef, pages: &[usize], fallback: &str) -> String {
    if let Some(label) = page_range_label(pages) {
        return label;
    }
    match sr {
        SpreadRef::Parent(i) => format!("parent-{}", i + 1),
        SpreadRef::Doc(_) => fallback.to_string(),
    }
}

/// Output pixel dimensions for `r` (points) from explicit `width`/`height` (proportional when only
/// one is set) or `ppi`. Returns `None` when the resulting raster would be empty or exceed the
/// renderer's pixel limits.
fn target_pixels(r: Rect, ppi: f64, width: Option<u32>, height: Option<u32>) -> Option<(u32, u32)> {
    if r.width() <= 0.0 || r.height() <= 0.0 || !r.width().is_finite() || !r.height().is_finite() {
        return None;
    }
    let (w, h) = match (width, height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => {
            let hf = (f64::from(w) * r.height() / r.width()).round().max(1.0);
            if !hf.is_finite() || hf > f64::from(MAX_SIDE) {
                return None;
            }
            (w, hf as u32)
        }
        (None, Some(h)) => {
            let wf = (f64::from(h) * r.width() / r.height()).round().max(1.0);
            if !wf.is_finite() || wf > f64::from(MAX_SIDE) {
                return None;
            }
            (wf as u32, h)
        }
        (None, None) => {
            let scale = ppi / 72.0;
            let wf = (r.width() * scale).round().max(1.0);
            let hf = (r.height() * scale).round().max(1.0);
            if !wf.is_finite() || !hf.is_finite() || wf > f64::from(MAX_SIDE) || hf > f64::from(MAX_SIDE) {
                return None;
            }
            (wf as u32, hf as u32)
        }
    };
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PAGE_PIXELS {
        return None;
    }
    Some((w, h))
}

/// Print resolution `(x, y)` in ppi that matches `pixels` across `r` (points). When neither
/// `width` nor `height` was requested, preserves the exact requested `ppi`.
fn target_dpi(r: Rect, pixels: (u32, u32), ppi: f64, width: Option<u32>, height: Option<u32>) -> (f64, f64) {
    if width.is_some() || height.is_some() { (f64::from(pixels.0) * 72.0 / r.width(), f64::from(pixels.1) * 72.0 / r.height()) } else { (ppi, ppi) }
}

/// Validates `dpi` against JPEG's representable density range (JFIF 1–65535 ppi for RGB/Gray,
/// EXIF 1–100000 ppi for CMYK), omitting and warning instead of silently clamping or dropping it.
fn checked_dpi(subject: &str, dpi: (f64, f64), kind: Kind, color: ImageColor, warnings: &mut Vec<String>) -> Option<(f64, f64)> {
    let (x, y) = dpi;
    if kind == Kind::Jpeg {
        let (max_dpi, valid) = if color == ImageColor::Cmyk {
            (100_000.0, x.is_finite() && y.is_finite() && (1.0..=100_000.0).contains(&x) && (1.0..=100_000.0).contains(&y))
        } else {
            (65_535.0, x.is_finite() && y.is_finite() && x >= 1.0 && y >= 1.0 && x.round() <= 65_535.0 && y.round() <= 65_535.0)
        };
        if !valid {
            warnings.push(format!(
                "{subject}: print resolution ({x:.1}\u{00d7}{y:.1} ppi) is outside JPEG's representable range (1\u{2013}{max_dpi:.0} ppi) and was omitted."
            ));
            return None;
        }
    }
    Some(dpi)
}

/// Human-readable size refusal naming whichever sizing control (`width`/`height` or `ppi`) drove
/// the raster dimensions.
fn size_error(subject: &str, ppi: f64, width: Option<u32>, height: Option<u32>) -> String {
    match (width, height) {
        (Some(w), Some(h)) => format!("{subject} is too large to render at {w}\u{00d7}{h} pixels"),
        (Some(w), None) => format!("{subject} is too large to render at {w} pixels wide"),
        (None, Some(h)) => format!("{subject} is too large to render at {h} pixels tall"),
        (None, None) => format!("{subject} is too large to render at {ppi} ppi"),
    }
}

/// `so_far` plus the base64 that `bytes` encode to, or an error when the images come to more than
/// `limit` of it. The length is projected from the encoded image rather than measured after
/// encoding it again, so the limit is not passed in order to discover it.
fn inline_total(id: &str, so_far: usize, bytes: usize, limit: usize) -> Result<usize> {
    let total = so_far.saturating_add(bytes.div_ceil(3) * 4);
    if total > limit {
        return Err(bad(
            id,
            format!(
                "these images come to more than {} MiB of base64, which is all this export returns at once: give it a `path` to write the files to, or export fewer pages",
                limit >> 20
            ),
        ));
    }
    Ok(total)
}

/// `file.exportPng`: each page (or spread), the selected objects, or a custom area as PNG,
/// optionally with a transparent background (#1581, #3332).
///
/// Transparent means no canvas fill *and* no paper fill: paper is what makes a page opaque, so a
/// transparent export leaves the alpha of whatever the artwork draws.
pub(super) fn export_png(s: &mut Session, p: &Value) -> Result<Value> {
    export_images(s, p, "file.exportPng", Kind::Png)
}

/// `file.exportJpeg`: each page (or spread), the selected objects, or a custom area as JPEG, at a
/// quality and in a colour space (RGB, CMYK or grey) of the caller's choice.
pub(super) fn export_jpeg(s: &mut Session, p: &Value) -> Result<Value> {
    export_images(s, p, "file.exportJpeg", Kind::Jpeg)
}

/// A switch given as anything but true or false is refused: `"true"` or `1` read as false
/// exported without what was asked for.
fn flag(id: &str, p: &Value, k: &str) -> Result<bool> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(bad(id, format!("{k} must be true or false, not {v}"))),
    }
}

fn pixel_dim_param(id: &str, p: &Value, k: &str) -> Result<Option<u32>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|&n| (1..=u64::from(MAX_SIDE)).contains(&n))
            .map(|n| Some(n as u32))
            .ok_or_else(|| bad(id, format!("{k} must be a whole number from 1 to {MAX_SIDE}, not {v}"))),
    }
}

fn area_param(id: &str, p: &Value) -> Result<Option<Rect>> {
    let Some(v) = p.get("area").filter(|v| !v.is_null()) else { return Ok(None) };
    let Some(a) = v.as_array().filter(|a| a.len() == 4) else {
        return Err(bad(id, format!("area must be [x0, y0, x1, y1], not {v}")));
    };
    let coords: Option<[f64; 4]> =
        (0..4).map(|i| a[i].as_f64().filter(|n| n.is_finite())).collect::<Option<Vec<_>>>().and_then(|c| c.try_into().ok());
    let Some([x0, y0, x1, y1]) = coords else {
        return Err(bad(id, format!("area must be four finite numbers [x0, y0, x1, y1], not {v}")));
    };
    if x1 <= x0 || y1 <= y0 {
        return Err(bad(id, "area must have a positive width and height"));
    }
    Ok(Some(Rect::new(x0, y0, x1, y1)))
}

fn color_param(id: &str, p: &Value, kind: Kind) -> Result<ImageColor> {
    let color = match p.get("colorSpace") {
        None | Some(Value::Null) => return Ok(ImageColor::Rgb),
        Some(Value::String(v)) => match v.to_ascii_lowercase().as_str() {
            "rgb" => ImageColor::Rgb,
            "cmyk" => ImageColor::Cmyk,
            "gray" | "grey" => ImageColor::Gray,
            _ => return Err(bad(id, format!("colorSpace must be rgb, cmyk or gray, not {v:?}"))),
        },
        Some(v) => return Err(bad(id, format!("colorSpace must be rgb, cmyk or gray, not {v}"))),
    };
    if color == ImageColor::Cmyk && kind == Kind::Png {
        return Err(bad(id, "PNG has no CMYK: export a JPEG for a CMYK image"));
    }
    Ok(color)
}

/// What an image export asks for, checked: the images it makes and the options of each.
struct Plan {
    targets: Vec<Target>,
    quality: u8,
    color: ImageColor,
    transparent: bool,
    path: Option<String>,
    warnings: Vec<String>,
}

fn plan(s: &Session, p: &Value, id: &str, kind: Kind) -> Result<Plan> {
    let st = s.doc()?;
    let count = st.doc.page_count();
    let ppi = match p.get("ppi") {
        None | Some(Value::Null) => DEFAULT_PPI,
        Some(v) => v
            .as_f64()
            .filter(|v| v.is_finite() && (MIN_PPI..=MAX_PPI).contains(v))
            .ok_or_else(|| bad(id, format!("ppi must be a number from {MIN_PPI} to {MAX_PPI}, not {v}")))?,
    };
    let quality = match p.get("quality") {
        None | Some(Value::Null) => DEFAULT_QUALITY,
        Some(v) => v
            .as_u64()
            .filter(|q| (1..=100).contains(q))
            .map(|q| q as u8)
            .ok_or_else(|| bad(id, format!("quality must be a whole number from 1 to 100, not {v}")))?,
    };
    let color = color_param(id, p, kind)?;
    let (transparent, bleed, spreads, selection) =
        (flag(id, p, "transparent")?, flag(id, p, "bleed")?, flag(id, p, "spreads")?, flag(id, p, "selection")?);
    let width = pixel_dim_param(id, p, "width")?;
    let height = pixel_dim_param(id, p, "height")?;
    let area = area_param(id, p)?;
    let has_pages = p.get("pages").is_some_and(|v| !v.is_null());
    let has_spread = p.get("spread").is_some_and(|v| !v.is_null());
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        // A path ending in a separator, `.` or `..` names a folder: `Path` ignores that part, so the files would land
        // beside it.
        Some(Value::String(v)) if !v.trim().is_empty() && !names_a_folder(v) => Some(v.clone()),
        Some(v) => return Err(bad(id, format!("path must be a file name, not {v}"))),
    };

    if selection && area.is_some() {
        return Err(bad(id, "choose either selection or area, not both"));
    }
    if selection {
        if has_pages {
            return Err(bad(id, "pages cannot be used with selection"));
        }
        if has_spread {
            return Err(bad(id, "spread cannot be used with selection"));
        }
        if spreads {
            return Err(bad(id, "spreads cannot be used with selection"));
        }
        if bleed {
            return Err(bad(id, "bleed cannot be used with selection"));
        }
    }
    if area.is_some() {
        if spreads {
            return Err(bad(id, "spreads cannot be used with area"));
        }
        if bleed {
            return Err(bad(id, "bleed cannot be used with area"));
        }
        if has_spread && has_pages {
            return Err(bad(id, "use either spread or pages with area, not both"));
        }
    } else if has_spread {
        return Err(bad(id, "spread applies only with area"));
    }

    let mut plan_warnings = Vec::new();
    let targets: Vec<Target> = if selection {
        let mut ids = st.selection.items.clone();
        if ids.is_empty()
            && let Some(t) = &st.selection.text
            && let Some(frame) = t.frame.or_else(|| st.doc.story(t.story).and_then(|story| story.frames.first().copied()))
        {
            ids.push(frame);
        }
        let bounds_opts = designcraft_render::RenderOptions { printing_only: true, ..Default::default() };
        if ids.is_empty() {
            let Some(anchored) = st.selection.anchored else {
                return Err(bad(id, "nothing is selected"));
            };
            let Some((sr, rect)) = designcraft_render::anchored_visual_bounds(&st.doc, &s.cache, anchored, &bounds_opts) else {
                return Err(bad(id, "the selected objects have nothing printable to export"));
            };
            let pages = spread_pages(&st.doc, sr);
            let label = target_label(sr, &pages, "selection");
            let subject = format!("selection on {label}");
            let pixels = target_pixels(rect, ppi, width, height).ok_or_else(|| bad(id, size_error(&subject, ppi, width, height)))?;
            let dpi = checked_dpi(&subject, target_dpi(rect, pixels, ppi, width, height), kind, color, &mut plan_warnings);
            vec![Target { spread: sr, rect, pixels, dpi, only: None, only_anchored: Some(anchored), paper: false, pages, label }]
        } else {
            let mut by_spread: Vec<(SpreadRef, Vec<ItemId>)> = Vec::new();
            for item_id in ids {
                let Some(loc) = st.doc.find(item_id) else { continue };
                if let Some((_, list)) = by_spread.iter_mut().find(|(sr, _)| *sr == loc.spread) {
                    if !list.contains(&item_id) {
                        list.push(item_id);
                    }
                } else {
                    by_spread.push((loc.spread, vec![item_id]));
                }
            }
            by_spread.sort_by_key(|(sr, _)| match *sr {
                SpreadRef::Doc(i) => (0u8, i),
                SpreadRef::Parent(i) => (1u8, i),
            });
            let mut out = Vec::new();
            for (sr, spread_ids) in by_spread {
                let pages = spread_pages(&st.doc, sr);
                let label = target_label(sr, &pages, "selection");
                let Some(rect) = designcraft_render::items_visual_bounds(&st.doc, &s.cache, sr, &spread_ids, &bounds_opts) else {
                    plan_warnings.push(format!("Selection on {label} has nothing printable and was skipped."));
                    continue;
                };
                let subject = format!("selection on {label}");
                let pixels = target_pixels(rect, ppi, width, height).ok_or_else(|| bad(id, size_error(&subject, ppi, width, height)))?;
                let dpi = checked_dpi(&subject, target_dpi(rect, pixels, ppi, width, height), kind, color, &mut plan_warnings);
                out.push(Target { spread: sr, rect, pixels, dpi, only: Some(spread_ids), only_anchored: None, paper: false, pages, label });
            }
            if out.is_empty() {
                return Err(bad(id, "the selected objects have nothing printable to export"));
            }
            out
        }
    } else if let Some(area) = area {
        let (sr, rect, pages) = if has_spread {
            let sr = crate::cmd::spread_param(p, id)?;
            if st.doc.spread(sr).is_none() {
                return Err(bad(id, "no such spread"));
            }
            (sr, area, spread_pages(&st.doc, sr))
        } else if has_pages {
            let pages = pages_param(id, p, count)?.unwrap_or_default();
            if pages.len() != 1 {
                return Err(bad(id, "area applies to a single page or spread"));
            }
            let abs = pages[0];
            let (si, pi) = st.doc.page_loc(abs).ok_or_else(|| bad(id, "no such page"))?;
            let origin = st.doc.spreads[si].pages[pi].bounds().origin().to_vec2();
            (SpreadRef::Doc(si), area + origin, vec![abs])
        } else {
            let sr = SpreadRef::Doc(0);
            if st.doc.spread(sr).is_none() {
                return Err(bad(id, "no pages to export"));
            }
            (sr, area, spread_pages(&st.doc, sr))
        };
        let label = target_label(sr, &pages, "area");
        let pixels = target_pixels(rect, ppi, width, height).ok_or_else(|| bad(id, size_error("area", ppi, width, height)))?;
        let dpi = checked_dpi("area", target_dpi(rect, pixels, ppi, width, height), kind, color, &mut plan_warnings);
        vec![Target { spread: sr, rect, pixels, dpi, only: None, only_anchored: None, paper: !transparent, pages, label }]
    } else {
        let pages = pages_param(id, p, count)?.unwrap_or_else(|| (0..count).collect());
        if pages.is_empty() {
            return Err(bad(id, "no pages to export"));
        }
        if spreads {
            let mut by_spread: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
            for &abs in &pages {
                if let Some((si, _)) = st.doc.page_loc(abs) {
                    by_spread.entry(si).or_default();
                }
            }
            for abs in 0..count {
                if let Some((si, _)) = st.doc.page_loc(abs)
                    && let Some(shown) = by_spread.get_mut(&si)
                {
                    shown.push(abs);
                }
            }
            let mut out = Vec::new();
            for (si, shown) in by_spread {
                let label = page_range_label(&shown).unwrap_or_else(|| "1".to_string());
                let subject = format!("page {label}");
                let (sr, rect) = Renderer::spread_export_rect(&st.doc, si, bleed).ok_or_else(|| bad(id, size_error(&subject, ppi, width, height)))?;
                let pixels = target_pixels(rect, ppi, width, height).ok_or_else(|| bad(id, size_error(&subject, ppi, width, height)))?;
                let dpi = checked_dpi(&subject, target_dpi(rect, pixels, ppi, width, height), kind, color, &mut plan_warnings);
                out.push(Target { spread: sr, rect, pixels, dpi, only: None, only_anchored: None, paper: !transparent, pages: shown, label });
            }
            out
        } else {
            let mut out = Vec::new();
            for &abs in &pages {
                let shown = vec![abs];
                let label = (abs + 1).to_string();
                let subject = format!("page {label}");
                let (sr, rect) = Renderer::page_export_rect(&st.doc, abs, bleed).ok_or_else(|| bad(id, size_error(&subject, ppi, width, height)))?;
                let pixels = target_pixels(rect, ppi, width, height).ok_or_else(|| bad(id, size_error(&subject, ppi, width, height)))?;
                let dpi = checked_dpi(&subject, target_dpi(rect, pixels, ppi, width, height), kind, color, &mut plan_warnings);
                out.push(Target { spread: sr, rect, pixels, dpi, only: None, only_anchored: None, paper: !transparent, pages: shown, label });
            }
            out
        }
    };
    Ok(Plan { targets, quality, color, transparent, path, warnings: plan_warnings })
}

/// The labels (`3`, `2-3`) the images of an export of `p` are numbered by, once its options are
/// checked: the same refusals as running `file.exportPng` (`png`) or `file.exportJpeg`, and
/// nothing is rendered or written. With several images, [`file_name`] puts each label into the
/// file's name.
pub fn image_labels(s: &Session, png: bool, p: &Value) -> Result<Vec<String>> {
    let (id, kind) = if png { ("file.exportPng", Kind::Png) } else { ("file.exportJpeg", Kind::Jpeg) };
    Ok(plan(s, p, id, kind)?.targets.into_iter().map(|t| t.label).collect())
}

fn export_images(s: &mut Session, p: &Value, id: &str, kind: Kind) -> Result<Value> {
    let st = s.doc()?;
    let Plan { targets, quality, color, transparent, path, warnings: plan_warnings } = plan(s, p, id, kind)?;

    let shown: Vec<usize> = targets.iter().flat_map(|t| t.pages.iter().copied()).collect();
    let mut warnings = plan_warnings;
    if !shown.is_empty() {
        warnings.extend(crate::cmd::preflight::overset_warnings(s, Some(&shown)));
        warnings.extend(crate::cmd::preflight::missing_glyph_warnings(s, Some(&shown)));
    }

    let mut renderer = Renderer::new();
    let mut out = Vec::new();
    let mut inline = 0;
    let numbered = targets.len() > 1;
    for t in &targets {
        let made = (|| -> Result<Value> {
            let label = &t.label;
            // Paper is artwork: a transparent background (or selection export) means not drawing
            // it either, or every page would be an opaque rectangle of paper colour.
            let opts = designcraft_render::RenderOptions {
                printing_only: true,
                rich_black: s.prefs.rich_black_output,
                paper: t.paper,
                background: (!transparent).then_some([255, 255, 255, 255]),
                only: t.only.clone(),
                only_anchored: t.only_anchored,
                ..Default::default()
            };
            // The rendered pixels are let go once encoded, before the file is written or turned
            // into base64, so an image never holds both at once.
            let (width, height, bytes) = {
                let img = renderer
                    .render_spread_rect_size(&st.doc, &s.cache, t.spread, t.rect, t.pixels, &opts)
                    .ok_or_else(|| bad(id, format!("page {label} is too large to render at {}\u{00d7}{} pixels", t.pixels.0, t.pixels.1)))?;
                let bytes = match kind {
                    Kind::Png => img.to_png_with_dpi(color, t.dpi),
                    Kind::Jpeg => img.to_jpeg_with_dpi(quality, color, t.dpi),
                }
                .map_err(|e| bad(id, format!("page {label}: {e}")))?;
                (img.width, img.height, bytes)
            };
            let pages: Vec<usize> = t.pages.iter().map(|p| p + 1).collect();
            let page = pages.first().copied().map(Value::from).unwrap_or(Value::Null);
            match &path {
                Some(path) => {
                    let file = file_name(path, label, numbered);
                    // Through the helper, which says there is no file system on the web.
                    write_file(&file, &bytes)?;
                    Ok(json!({"path": file, "page": page, "pages": pages, "label": label, "bytes": bytes.len(), "width": width, "height": height}))
                }
                None => {
                    // Before keeping it: an export with no path holds every image's base64 at once.
                    inline = inline_total(id, inline, bytes.len(), MAX_INLINE_BYTES)?;
                    Ok(json!({
                        "page": page, "pages": pages, "label": label, "base64": crate::cmd::file::base64_encode(&bytes),
                        "bytes": bytes.len(), "width": width, "height": height
                    }))
                }
            }
        })();
        match made {
            Ok(entry) => out.push(entry),
            // The files before it stay on disk.
            Err(e) if path.is_some() && !out.is_empty() => return Err(bad(id, format!("{e}; the {} file(s) before it were written", out.len()))),
            Err(e) => return Err(e),
        }
    }
    let key = if path.is_some() { "files" } else { "images" };
    Ok(json!({key: out, "pages": shown.len(), "warnings": warnings}))
}

/// Whether `path` ends in a separator, `.` or `..`.
fn names_a_folder(path: &str) -> bool {
    matches!(path.rsplit(std::path::is_separator).next(), Some("" | "." | ".."))
}

/// `page.jpg` for one image, `page-3.jpg` for page 3 of several (`page-2-3.jpg` for the spread of
/// pages 2 and 3): the number goes before the extension, as other layout applications name a
/// range of pages exported as images.
pub fn file_name(path: &str, label: &str, numbered: bool) -> String {
    if !numbered {
        return path.to_string();
    }
    // The host's path rules: a backslash is a file name character on Unix and a separator on
    // Windows, and a dot in a folder name is no extension.
    let file = std::path::Path::new(path);
    match (file.file_stem(), file.extension()) {
        (Some(stem), Some(ext)) => {
            let name = format!("{}-{label}.{}", stem.to_string_lossy(), ext.to_string_lossy());
            file.with_file_name(name).to_string_lossy().into_owned()
        }
        _ => format!("{path}-{label}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MAX_INLINE_BYTES, file_name, inline_total};
    use crate::Session;
    use crate::cmd::base64_decode;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dc-export-images-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `n` pages; the first has a black box and the rest are empty.
    fn pages_with_a_box(n: u32) -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": n, "facingPages": false, "width": 100, "height": 50})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 90, 40]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        s
    }

    /// The alpha and red of a corner pixel (away from the artwork) and of the middle (on it).
    fn corner_and_middle(png: &[u8]) -> ((u8, u8), (u8, u8)) {
        let img = designcraft_images::decode_rgba(png).expect("the export is a readable image");
        let at = |x: u32, y: u32| {
            let p = img.get_pixel(x, y).0;
            (p[3], p[0])
        };
        (at(2, 2), at(img.width() / 2, img.height() / 2))
    }

    /// Colour components of a JPEG (1 grey, 3 RGB, 4 CMYK), from its frame header.
    fn jpeg_components(b: &[u8]) -> u8 {
        let mut i = 2;
        while i + 9 < b.len() {
            let marker = b[i + 1];
            let len = usize::from(b[i + 2]) << 8 | usize::from(b[i + 3]);
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                return b[i + 9];
            }
            i += 2 + len;
        }
        panic!("no frame header");
    }

    /// The base64 an export with no `path` returns is bounded in all: the images are held in the
    /// response at once, and the renderer's limit is per image.
    #[test]
    fn the_images_an_inline_export_returns_are_bounded_in_all() {
        const ID: &str = "file.exportPng";
        // Three bytes encode to four.
        assert_eq!(inline_total(ID, 0, 3, 8).unwrap(), 4);
        assert_eq!(inline_total(ID, 4, 3, 8).unwrap(), 8, "a total that is exactly the limit is still within it");
        let err = inline_total(ID, 8, 3, 8).unwrap_err().to_string();
        assert!(err.contains("more than 0 MiB of base64") && err.contains("`path`"), "it says what to do instead: {err}");
        // A partial group still costs a whole quartet, so the projection never under-counts.
        assert_eq!(inline_total(ID, 0, 1, 4).unwrap(), 4);
        let err = inline_total(ID, MAX_INLINE_BYTES, 1, MAX_INLINE_BYTES).unwrap_err().to_string();
        assert!(err.contains("more than 128 MiB"), "{err}");

        // Within the limit nothing changes: four pages at 300 ppi come back whole, inline.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 612, "height": 792, "pages": 4, "facingPages": false})).unwrap();
        let r = s.execute("file.exportPng", &json!({"ppi": 300})).unwrap();
        let images = r["images"].as_array().expect("images").clone();
        assert_eq!(images.len(), 4, "{r}");
        let total: usize = images.iter().map(|i| i["base64"].as_str().unwrap_or("").len()).sum();
        assert!(total > 0 && total < MAX_INLINE_BYTES, "{total} bytes of base64");
        for (i, image) in images.iter().enumerate() {
            assert_eq!(image["page"], json!(i + 1), "{image}");
            assert!(base64_decode(image["base64"].as_str().unwrap()).starts_with(b"\x89PNG"), "page {} is a PNG", i + 1);
        }
    }

    /// With `path`, every page is its own file, numbered when there are several (`out-1.png`,
    /// `out-2.png`) and named as given for one; each entry gives the file's path, page, byte count
    /// and pixel size, and the file holds those bytes.
    #[test]
    fn pages_exported_to_a_path_are_files_of_their_own() {
        let dir = temp_dir("png-files");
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

    /// `bleed: true` adds the document bleed on every side; without it the page is its own size.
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

    /// A switch that is not true or false, a path that is not a file name and options a format
    /// can't honour are refused, and nothing is written.
    #[test]
    fn options_that_cannot_be_honoured_are_refused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "width": 100, "height": 50})).unwrap();
        let dir = temp_dir("refused");
        let path = dir.join("p.png").to_string_lossy().into_owned();
        let refused = |s: &mut Session, id: &str, p: serde_json::Value, needle: &str| {
            let err = s.execute(id, &p).unwrap_err().to_string();
            assert!(err.contains(needle), "{p}: {err}");
        };
        for (k, v) in [("transparent", json!("true")), ("transparent", json!(1)), ("bleed", json!("yes")), ("spreads", json!([true]))] {
            refused(&mut s, "file.exportPng", json!({"path": path, k: v}), &format!("{k} must be true or false"));
        }
        refused(&mut s, "file.exportPng", json!({"path": 5}), "path must be a file name");
        refused(&mut s, "file.exportPng", json!({"path": ""}), "path must be a file name");
        refused(&mut s, "file.exportPng", json!({"path": format!("{path}/")}), "path must be a file name");
        for tail in ["/.", "/..", "/./"] {
            refused(&mut s, "file.exportPng", json!({"path": format!("{path}{tail}")}), "path must be a file name");
        }
        refused(&mut s, "file.exportPng", json!({"colorSpace": "cmyk"}), "PNG has no CMYK");
        // Each command takes only the options its format has.
        refused(&mut s, "file.exportPng", json!({"quality": 50}), "unknown parameter `quality`");
        refused(&mut s, "file.exportJpeg", json!({"transparent": true}), "unknown parameter `transparent`");
        refused(&mut s, "file.exportJpeg", json!({"colorSpace": "lab"}), "colorSpace must be");
        for q in [json!(0), json!(101), json!(2.5), json!("high")] {
            refused(&mut s, "file.exportJpeg", json!({"quality": q}), "quality must be");
        }
        refused(&mut s, "file.exportJpeg", json!({"ppi": 5000}), "ppi must be");
        assert!(!std::path::Path::new(&path).exists(), "nothing written");
        assert!(s.execute("file.exportPng", &json!({"transparent": null, "bleed": false})).is_ok(), "null and false are fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The commands are offered only with a document open.
    #[test]
    fn exporting_images_is_unavailable_until_there_is_a_document() {
        let mut s = Session::new();
        for id in ["file.exportPng", "file.exportJpeg"] {
            let offered = |s: &Session| s.commands().into_iter().find(|c| c.id == id).expect("the command is listed");
            let before = offered(&s);
            assert!(!before.enabled && before.disabled_reason.is_some(), "{id} is not offered without a document");
            assert!(s.execute(id, &json!({})).is_err(), "and running it anyway is refused");
        }
        s.execute("file.new", &json!({"pages": 1, "width": 100, "height": 50})).unwrap();
        assert!(s.commands().into_iter().filter(|c| c.id.starts_with("file.exportPng") || c.id.starts_with("file.exportJpeg")).all(|c| c.enabled));
    }

    /// PNG export writes one file per page at a chosen resolution, and can leave the background
    /// transparent (#1581).
    #[test]
    fn every_page_is_its_own_png_and_can_be_transparent() {
        let mut s = pages_with_a_box(2);

        // All pages by default, one image each, numbered from 1.
        let r = s.execute("file.exportPng", &json!({"ppi": 72})).unwrap();
        let images = r["images"].as_array().expect("one entry per page").clone();
        assert_eq!((r["pages"].as_u64(), images.len()), (Some(2), 2));
        assert_eq!(images.iter().map(|i| i["page"].as_u64().unwrap()).collect::<Vec<_>>(), vec![1, 2]);
        // 100 x 50 pt at 72 ppi is 100 x 50 px.
        assert_eq!((images[0]["width"].as_u64(), images[0]["height"].as_u64()), (Some(100), Some(50)));

        // The default background is white and opaque.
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

        // Resolution: 300 ppi is 300/72 of the pt size, and the file says so.
        let r = s.execute("file.exportPng", &json!({"ppi": 300, "pages": [1]})).unwrap();
        assert_eq!(r["images"][0]["width"].as_u64(), Some((100.0 * 300.0 / 72.0_f64).round() as u64));
        let png = base64_decode(r["images"][0]["base64"].as_str().unwrap());
        let (x, y) = designcraft_images::raster_resolution(&png).expect("the PNG records its resolution");
        assert!((x - 300.0).abs() < 1.0 && (y - 300.0).abs() < 1.0, "{x} x {y} ppi");
        // And a resolution the renderer cannot mean is refused rather than clamped silently.
        assert!(s.execute("file.exportPng", &json!({"ppi": 0})).is_err());
        assert!(s.execute("file.exportPng", &json!({"ppi": 5000})).is_err());
    }

    /// JPEG export: a page range as files, the quality, resolution and colour space asked for.
    #[test]
    fn pages_export_as_jpeg_files_in_the_colour_space_asked_for() {
        let dir = temp_dir("jpeg");
        let mut s = pages_with_a_box(3);
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();

        // A range: only those pages, each its own numbered file, JPEG bytes, resolution recorded.
        let r = s.execute("file.exportJpeg", &json!({"path": path("p.jpg"), "pages": "2-3", "ppi": 144})).unwrap();
        let files = r["files"].as_array().expect("files").clone();
        assert_eq!(files.len(), 2, "{r}");
        for (f, n) in files.iter().zip([2, 3]) {
            let bytes = std::fs::read(dir.join(format!("p-{n}.jpg"))).unwrap();
            assert!(bytes.starts_with(b"\xFF\xD8") && f["bytes"] == json!(bytes.len()), "{f}");
            assert_eq!((f["width"].clone(), f["height"].clone()), (json!(200), json!(100)), "{f}");
            assert_eq!(jpeg_components(&bytes), 3, "RGB by default");
            let (x, _) = designcraft_images::raster_resolution(&bytes).expect("the JPEG records its resolution");
            assert!((x - 144.0).abs() < 1.0, "{x} ppi");
        }
        assert!(!dir.join("p-1.jpg").exists(), "page 1 was not asked for");

        // Colour space: one component for grey, four for CMYK.
        for (space, components) in [("gray", 1), ("grey", 1), ("rgb", 3), ("cmyk", 4)] {
            let r = s.execute("file.exportJpeg", &json!({"pages": [1], "ppi": 72, "colorSpace": space})).unwrap();
            let jpeg = base64_decode(r["images"][0]["base64"].as_str().unwrap());
            assert_eq!(jpeg_components(&jpeg), components, "{space}");
        }

        // Quality: a lower setting is a smaller file for the same page.
        let size = |s: &mut Session, q: u32| {
            let r = s.execute("file.exportJpeg", &json!({"pages": [1], "ppi": 300, "quality": q})).unwrap();
            r["images"][0]["bytes"].as_u64().unwrap()
        };
        assert!(size(&mut s, 10) < size(&mut s, 95));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A black box is black in every colour space: grey and RGB read the same, and CMYK is mostly
    /// black ink.
    #[test]
    fn jpeg_colour_spaces_keep_the_artwork() {
        let mut s = pages_with_a_box(2);
        for space in ["rgb", "gray"] {
            let r = s.execute("file.exportJpeg", &json!({"pages": [1], "ppi": 72, "colorSpace": space})).unwrap();
            let jpeg = base64_decode(r["images"][0]["base64"].as_str().unwrap());
            let ((_, corner), (_, middle)) = corner_and_middle(&jpeg);
            assert!(corner > 200 && middle < 60, "{space}: paper is light and the box is dark: {corner} / {middle}");
        }
        let r = s.execute("file.exportJpeg", &json!({"pages": [1], "ppi": 72, "colorSpace": "cmyk"})).unwrap();
        let jpeg = base64_decode(r["images"][0]["base64"].as_str().unwrap());
        let decoded = designcraft_images::decode_rgba(&jpeg).expect("a CMYK JPEG reads back");
        let (w, h) = decoded.dimensions();
        let (corner, middle) = (decoded.get_pixel(2, 2).0, decoded.get_pixel(w / 2, h / 2).0);
        assert!(corner[0] > 200 && middle[0] < 80, "paper white, box black after the round trip: {corner:?} / {middle:?}");
    }

    /// Spreads: a facing document's pages 2 and 3 are one image twice as wide as a page, and the
    /// pages a spread shows count once however many of them were asked for.
    #[test]
    fn spreads_export_as_one_image_each() {
        let dir = temp_dir("spreads");
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": true, "width": 100, "height": 50})).unwrap();
        let size = |r: &serde_json::Value, i: usize| (r["images"][i]["width"].as_u64().unwrap(), r["images"][i]["height"].as_u64().unwrap());
        let r = s.execute("file.exportJpeg", &json!({"ppi": 72, "spreads": true})).unwrap();
        // Page 1 alone, pages 2-3, page 4 alone.
        assert_eq!(r["images"].as_array().unwrap().len(), 3, "{r}");
        assert_eq!((size(&r, 0), size(&r, 1), size(&r, 2)), ((100, 50), (200, 50), (100, 50)));
        assert_eq!(r["images"][1]["pages"], json!([2, 3]));
        // Asking for one page of the spread, or both, is the same single image.
        for pages in [json!([3]), json!([2, 3])] {
            let r = s.execute("file.exportJpeg", &json!({"ppi": 72, "spreads": true, "pages": pages})).unwrap();
            assert_eq!((r["images"].as_array().unwrap().len(), size(&r, 0)), (1, (200, 50)), "{r}");
        }
        // The bleed goes around the whole spread, not around each page.
        s.execute("file.new", &json!({"pages": 4, "facingPages": true, "width": 100, "height": 50, "bleed": 9})).unwrap();
        let r = s.execute("file.exportJpeg", &json!({"ppi": 72, "spreads": true, "bleed": true})).unwrap();
        assert_eq!((size(&r, 0), size(&r, 1)), ((118, 68), (218, 68)), "{r}");
        s.execute("file.new", &json!({"pages": 4, "facingPages": true, "width": 100, "height": 50})).unwrap();
        // Several spreads become files named for the pages they show.
        let out = dir.join("book.jpg").to_string_lossy().into_owned();
        s.execute("file.exportJpeg", &json!({"path": out, "ppi": 72, "spreads": true})).unwrap();
        for name in ["book-1.jpg", "book-2-3.jpg", "book-4.jpg"] {
            assert!(dir.join(name).is_file(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write that fails partway says how many files were written before it.
    #[test]
    fn a_failed_write_reports_the_files_already_written() {
        let dir = temp_dir("partway");
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 100, "height": 50})).unwrap();
        // The second file's name is a directory, so only the first can be written.
        std::fs::create_dir(dir.join("out-2.jpg")).unwrap();
        let out = dir.join("out.jpg").to_string_lossy().into_owned();
        let err = s.execute("file.exportJpeg", &json!({"path": out, "ppi": 72})).unwrap_err().to_string();
        assert!(err.contains("1 file(s) before it were written"), "{err}");
        assert!(dir.join("out-1.jpg").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The page number goes before the extension; a dot in a folder name is not an extension.
    #[test]
    fn file_names_carry_the_page_number_only_when_there_are_several() {
        assert_eq!(file_name("out.png", "3", true), "out-3.png");
        assert_eq!(file_name("out.png", "1", false), "out.png");
        assert_eq!(file_name("out.png", "2-3", true), "out-2-3.png");
        assert_eq!(file_name("dir.v2/out", "2", true), "dir.v2/out-2");
        assert_eq!(file_name("out", "2", true), "out-2");
        assert_eq!(file_name("dir/.png", "2", true), "dir/.png-2", "a name that is only an extension has no stem");
        #[cfg(unix)]
        assert_eq!(file_name("weird\\.png", "1", true), "weird\\-1.png", "a backslash is part of the name on Unix");
    }

    /// Selection export renders only the selected objects (single, multiple, grouped, or direct-
    /// selected child) cropped tightly to their visual bounds, leaving unselected items out.
    #[test]
    fn selection_export_renders_only_selected_objects_cropped_to_bounds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 200, "height": 200})).unwrap();
        // Selected black box at [20, 30, 80, 70] (60 x 40 pt), and an unselected red box overlapping right next to it.
        let black = s.execute("frame.create", &json!({"rect": [20, 30, 80, 70]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [black], "swatch": "[Black]"})).unwrap();
        let other = s.execute("frame.create", &json!({"rect": [20, 30, 150, 150]})).unwrap()["id"].clone();
        s.execute("swatch.create", &json!({"name": "Red", "color": [255, 0, 0]})).unwrap();
        s.execute("object.fill", &json!({"ids": [other], "swatch": "Red"})).unwrap();

        // Select only the black box: dimensions match its 60x40 bounds and red is absent.
        s.execute("selection.set", &json!({"ids": [black]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(60), Some(40)));
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        let mid = img.get_pixel(30, 20).0;
        assert!(mid[3] == 255 && mid[0] < 40 && mid[1] < 40 && mid[2] < 40, "only the black box is drawn: {mid:?}");

        // Group two separated boxes: exporting the group includes both and leaves the gap transparent.
        let second = s.execute("frame.create", &json!({"rect": [100, 30, 140, 70]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [second], "swatch": "[Black]"})).unwrap();
        s.execute("selection.set", &json!({"ids": [black, second]})).unwrap();
        let group = s.execute("object.group", &json!({})).unwrap()["id"].clone();
        s.execute("selection.set", &json!({"ids": [group]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(120), Some(40)));
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert_eq!(img.get_pixel(70, 20).0[3], 0, "the gap between the grouped boxes is transparent");
        assert!(img.get_pixel(10, 20).0[3] == 255 && img.get_pixel(110, 20).0[3] == 255, "both members of the group draw");

        // Direct-selecting a single child inside the group exports only that child.
        s.execute("selection.set", &json!({"ids": [second]})).unwrap();
        let r = s.execute("file.exportJpeg", &json!({"selection": true, "ppi": 72})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(40), Some(40)));
        let jpeg = base64_decode(r["images"][0]["base64"].as_str().unwrap());
        assert!(jpeg.starts_with(b"\xFF\xD8"));

        // Stroke outset grows the exported bounds so outer strokes are not clipped.
        let stroked = s.execute("frame.create", &json!({"rect": [10, 100, 50, 140]})).unwrap()["id"].clone();
        s.execute("object.stroke", &json!({"ids": [stroked], "swatch": "[Black]", "weight": 6, "align": "outside"})).unwrap();
        s.execute("selection.set", &json!({"ids": [stroked]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(52), Some(52)));
    }

    /// Custom area export renders only the requested rectangle on the chosen page or spread.
    #[test]
    fn custom_area_export_crops_to_the_requested_rectangle() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 100, "height": 80})).unwrap();
        // Put a black box on the left half of page 1, and another on page 3 (right page of spread 1: x in 100..200).
        let p1_box = s.execute("frame.create", &json!({"spread": 0, "rect": [10, 10, 40, 40]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [p1_box], "swatch": "[Black]"})).unwrap();
        let p3_box = s.execute("frame.create", &json!({"spread": 1, "rect": [120, 20, 180, 60]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [p3_box], "swatch": "[Black]"})).unwrap();

        // Area covering only the black box on page 1 -> solid black 30x30 px at 72 ppi.
        let r = s.execute("file.exportPng", &json!({"area": [10, 10, 40, 40], "ppi": 72})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(30), Some(30)));
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.get_pixel(15, 15).0[0] < 40, "cropped area contains the box");

        // Area in the empty right half of page 1 with transparent PNG -> completely transparent.
        let r = s.execute("file.exportPng", &json!({"area": [60, 10, 90, 40], "ppi": 72, "transparent": true})).unwrap();
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert_eq!(img.get_pixel(15, 15).0[3], 0, "empty area is transparent");

        // Area on page 3 addressed via `pages: "3"` uses page-local coordinates (x=20..80 on page 3 -> spread x=120..180).
        let r = s.execute("file.exportJpeg", &json!({"pages": "3", "area": [20, 20, 80, 60], "ppi": 72})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(60), Some(40)));
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.get_pixel(30, 20).0[0] < 40, "page-local area hits page 3's black box");

        // Same area addressed in spread coordinates via `spread: 1`.
        let r = s.execute("file.exportPng", &json!({"spread": 1, "area": [120, 20, 180, 60], "ppi": 144})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(120), Some(80)));
    }

    /// Custom pixel dimensions scale proportionally when one side is given, or match exact width and height.
    #[test]
    fn custom_dimensions_size_the_exported_image() {
        let mut s = pages_with_a_box(1); // 100 x 50 pt (2:1 aspect ratio)
        let r = s.execute("file.exportPng", &json!({"width": 300})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(300), Some(150)));
        let r = s.execute("file.exportJpeg", &json!({"height": 80})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(160), Some(80)));
        let r = s.execute("file.exportPng", &json!({"area": [10, 10, 90, 40], "width": 200, "height": 120})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(200), Some(120)));
    }

    /// Conflicting or invalid selection, area, spread, and dimension options are refused cleanly.
    #[test]
    fn invalid_selection_area_and_dimension_options_are_refused() {
        let mut s = pages_with_a_box(2);
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        let refused = |s: &mut Session, id: &str, p: serde_json::Value, needle: &str| {
            let err = s.execute(id, &p).unwrap_err().to_string();
            assert!(err.contains(needle), "{p}: {err}");
        };
        refused(&mut s, "file.exportPng", json!({"selection": true}), "nothing is selected");
        refused(&mut s, "file.exportPng", json!({"selection": "yes"}), "selection must be true or false");
        refused(&mut s, "file.exportPng", json!({"selection": true, "area": [0, 0, 10, 10]}), "not both");
        refused(&mut s, "file.exportPng", json!({"selection": true, "pages": "1"}), "pages cannot be used with selection");
        refused(&mut s, "file.exportPng", json!({"selection": true, "spreads": true}), "spreads cannot be used with selection");
        refused(&mut s, "file.exportPng", json!({"selection": true, "bleed": true}), "bleed cannot be used with selection");
        refused(&mut s, "file.exportPng", json!({"area": [10, 10, 10, 20]}), "positive width and height");
        refused(&mut s, "file.exportPng", json!({"area": [20, 10, 10, 20]}), "positive width and height");
        refused(&mut s, "file.exportPng", json!({"area": [0, 0, 10]}), "area must be");
        refused(&mut s, "file.exportPng", json!({"area": [0, 0, 10, 10], "spreads": true}), "spreads cannot be used with area");
        refused(&mut s, "file.exportPng", json!({"area": [0, 0, 10, 10], "bleed": true}), "bleed cannot be used with area");
        refused(&mut s, "file.exportPng", json!({"area": [0, 0, 10, 10], "spread": 0, "pages": "1"}), "not both");
        refused(&mut s, "file.exportPng", json!({"area": [0, 0, 10, 10], "pages": "1-2"}), "single page");
        refused(&mut s, "file.exportPng", json!({"area": [0, 0, 10, 10], "spread": 99}), "no such spread");
        refused(&mut s, "file.exportPng", json!({"spread": 0}), "spread applies only with area");
        refused(&mut s, "file.exportJpeg", json!({"width": 0}), "width must be");
        refused(&mut s, "file.exportJpeg", json!({"height": 70000}), "height must be");
        refused(&mut s, "file.exportJpeg", json!({"width": 10.5}), "width must be");
        // Pixel-dimension size errors do not blame ppi.
        let err = s.execute("file.exportPng", &json!({"width": 30000, "height": 30000})).unwrap_err().to_string();
        assert!(err.contains("pixels") && !err.contains("ppi"), "{err}");
    }

    /// Custom width/height exports record the effective print resolution that matches their pixels
    /// over the exported rectangle, rather than the default 300 ppi.
    #[test]
    fn custom_dimensions_record_matching_print_resolution() {
        let mut s = pages_with_a_box(1); // 100 x 50 pt
        let r = s.execute("file.exportPng", &json!({"width": 1200})).unwrap();
        let png = base64_decode(r["images"][0]["base64"].as_str().unwrap());
        let (x, y) = designcraft_images::raster_resolution(&png).expect("PNG records resolution");
        let expected = 1200.0 * 72.0 / 100.0; // 864 ppi
        assert!((x - expected).abs() < 2.0 && (y - expected).abs() < 2.0, "got {x}x{y}, expected ~{expected}");

        let r = s.execute("file.exportJpeg", &json!({"area": [10, 10, 90, 40], "width": 200, "height": 120})).unwrap();
        let jpg = base64_decode(r["images"][0]["base64"].as_str().unwrap());
        let (x, y) = designcraft_images::raster_resolution(&jpg).expect("JPEG records resolution");
        assert!((x - 180.0).abs() < 2.0 && (y - 288.0).abs() < 2.0, "got {x}x{y}, expected ~180x288");
    }

    /// Selection bounds include miter tips on rotated shapes, glyphs of type on a path, and
    /// centered strokes on open paths even when align is Inside.
    #[test]
    fn selection_bounds_include_miter_tips_path_text_and_open_inside_strokes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 200, "height": 200})).unwrap();

        // 40x40 square rotated 45 deg with a 10 pt centered mitered stroke: diagonal tips reach
        // ~7.07 pt beyond the path vertices, exceeding the naive 5 pt stroke_outset.
        let sq = s.execute("frame.create", &json!({"rect": [60, 60, 100, 100]})).unwrap()["id"].clone();
        s.execute("object.stroke", &json!({"ids": [sq], "swatch": "[Black]", "weight": 10, "align": "center", "join": "miter"})).unwrap();
        s.execute("transform.rotate", &json!({"ids": [sq], "angle": 45})).unwrap();
        s.execute("selection.set", &json!({"ids": [sq]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        let w = r["images"][0]["width"].as_u64().unwrap();
        let h = r["images"][0]["height"].as_u64().unwrap();
        let naive = (40.0 * std::f64::consts::SQRT_2 + 10.0).round() as u64;
        assert!(w > naive && h > naive, "miter tips widen exported bounds beyond naive outset: {w}x{h} vs {naive}");

        // Type on a horizontal unstroked path: glyphs sit above the zero-height path and must export.
        let line = s.execute("line.create", &json!({"a": [20, 150], "b": [160, 150]})).unwrap()["id"].clone();
        s.execute("object.stroke", &json!({"ids": [line], "swatch": "[None]", "weight": 0})).unwrap();
        s.execute("type.onPath", &json!({"id": line, "text": "Hello"})).unwrap();
        s.execute("selection.set", &json!({"ids": [line]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.height() > 5, "path text has glyph height: {}x{}", img.width(), img.height());
        assert!(img.pixels().any(|p| p.0[3] > 200), "path text glyphs are drawn");

        // Horizontal open line with Inside-aligned stroke renders centered and must export.
        let open = s.execute("line.create", &json!({"a": [20, 180], "b": [120, 180]})).unwrap()["id"].clone();
        s.execute("object.stroke", &json!({"ids": [open], "swatch": "[Black]", "weight": 6, "align": "inside"})).unwrap();
        s.execute("selection.set", &json!({"ids": [open]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        assert!(r["images"][0]["height"].as_u64().unwrap() >= 6, "{r}");
    }

    /// Direct-selecting an item inside a Paste Into frame exports it clipped to the frame.
    #[test]
    fn selection_export_clips_direct_selected_paste_into_child() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 200, "height": 200})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [50, 50, 90, 90]})).unwrap()["id"].clone();
        let big = s.execute("frame.create", &json!({"rect": [10, 10, 150, 150]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [big], "swatch": "[Black]"})).unwrap();
        s.execute("selection.set", &json!({"ids": [big]})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": [host]})).unwrap();
        s.execute("edit.pasteInto", &json!({})).unwrap();

        let host_id = designcraft_doc::ItemId(host.as_u64().unwrap());
        let child_id = s.doc().unwrap().doc.item(host_id).unwrap().children()[0].id;
        s.execute("selection.set", &json!({"ids": [child_id.0]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(40), Some(40)));
    }

    /// Distant pasteboard items beyond the canvas-culling margin still render in selection and area
    /// exports, and selected anchored objects export cleanly.
    #[test]
    fn distant_pasteboard_anchored_selection_and_skipped_spread_warnings() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 100, "height": 100})).unwrap();

        // Item placed far on the pasteboard (> 2000 pt from page).
        let far = s.execute("frame.create", &json!({"rect": [3000, 10, 3040, 50]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [far], "swatch": "[Black]"})).unwrap();
        s.execute("selection.set", &json!({"ids": [far]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.get_pixel(20, 20).0[3] == 255 && img.get_pixel(20, 20).0[0] < 40, "distant selection renders");
        assert_eq!(r["images"][0]["label"], json!("1"));

        let r = s.execute("file.exportPng", &json!({"area": [3000, 10, 3040, 50], "ppi": 72, "transparent": true})).unwrap();
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.get_pixel(20, 20).0[3] == 255 && img.get_pixel(20, 20).0[0] < 40, "distant area renders");

        // Skipping a spread whose selection has nothing printable emits a warning.
        let nonprint = s.execute("frame.create", &json!({"spread": 1, "rect": [10, 10, 40, 40]})).unwrap()["id"].clone();
        s.execute("object.attributes", &json!({"ids": [nonprint], "nonprinting": true})).unwrap();
        s.execute("selection.set", &json!({"ids": [far, nonprint]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72})).unwrap();
        assert_eq!(r["images"].as_array().unwrap().len(), 1);
        let warnings = r["warnings"].as_array().unwrap();
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("skipped"))), "expected skipped warning: {warnings:?}");

        // Selected anchored object exports cleanly.
        let tf = s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "text", "text": "ab"})).unwrap();
        let story = tf["story"].clone();
        let badge = s.execute("frame.create", &json!({"rect": [0, 0, 20, 16]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [badge], "swatch": "[Black]"})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [badge], "story": story, "pos": 1})).unwrap();
        s.execute("anchored.select", &json!({"story": story, "index": 0})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(20), Some(16)));
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.get_pixel(10, 8).0[3] == 255 && img.get_pixel(10, 8).0[0] < 40, "anchored object renders");
    }

    /// Selecting an object anchored inside another anchored text frame resolves its composed
    /// ancestors and exports it instead of failing as nothing printable.
    #[test]
    fn nested_anchored_object_selection_exports() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 200, "height": 150})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [10, 10, 180, 120], "content": "text", "text": "Host "})).unwrap();
        let host_sid = host["story"].clone();
        let outer = s.execute("frame.create", &json!({"rect": [0, 0, 80, 40], "content": "text", "text": "Out"})).unwrap();
        let outer_id = outer["id"].clone();
        let outer_sid = outer["story"].clone();
        let inner = s.execute("frame.create", &json!({"rect": [0, 0, 22, 18]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [inner], "swatch": "[Black]"})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [outer_id], "story": host_sid, "pos": 5, "position": "inline"})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": outer_sid, "pos": 0, "position": "inline"})).unwrap();
        s.execute("anchored.select", &json!({"story": outer_sid, "index": 0})).unwrap();

        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        assert_eq!((r["images"][0]["width"].as_u64(), r["images"][0]["height"].as_u64()), (Some(22), Some(18)));
        let img = designcraft_images::decode_rgba(&base64_decode(r["images"][0]["base64"].as_str().unwrap())).unwrap();
        assert!(img.get_pixel(11, 9).0[3] == 255 && img.get_pixel(11, 9).0[0] < 40, "nested anchored object renders");
    }

    /// A custom-positioned anchored object inside a table cell that extends past the host frame
    /// is included in selection-export bounds rather than cropped.
    #[test]
    fn table_cell_anchored_object_is_included_in_selection_bounds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 300, "height": 200})).unwrap();
        let tf = s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "text", "text": ""})).unwrap();
        let frame_id = tf["id"].clone();
        let host_sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        let badge_id = s.execute("frame.create", &json!({"rect": [0, 0, 20, 20]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [badge_id], "swatch": "[Black]"})).unwrap();
        let badge_item = s.doc().unwrap().doc.item(designcraft_doc::ItemId(badge_id)).unwrap().clone();
        s.execute("edit.clear", &json!({"ids": [badge_id]})).unwrap();
        s.edit(move |doc, _| {
            let story = doc.story_mut(host_sid).unwrap();
            let table_id = *story.tables.keys().next().unwrap();
            let table = std::sync::Arc::make_mut(story.tables.get_mut(&table_id).unwrap());
            let cell_story = &mut table.cells[0].text;
            cell_story.insert(0, &designcraft_doc::OBJECT_MARK.to_string());
            let obj = designcraft_doc::AnchoredObject::new(
                badge_item,
                designcraft_doc::AnchorPosition::Custom {
                    x_relative: Default::default(),
                    y_relative: Default::default(),
                    x_offset: 140.0,
                    y_offset: 0.0,
                    object_point: 0,
                    ref_point: 0,
                    keep_within_column: false,
                    spine_relative: false,
                },
            );
            cell_story.insert_object(0, obj);
            Ok(())
        })
        .unwrap();
        s.execute("selection.set", &json!({"ids": [frame_id]})).unwrap();
        let r = s.execute("file.exportPng", &json!({"selection": true, "ppi": 72, "transparent": true})).unwrap();
        let width = r["images"][0]["width"].as_u64().unwrap();
        assert!(width > 120, "table cell anchored object extends exported bounds beyond host frame (80 pt): {width}");
    }

    /// JPEG exports whose computed DPI falls outside JFIF's 1–65535 ppi range keep their pixel
    /// dimensions, omit the density field instead of clamping it, and emit a warning.
    #[test]
    fn jpeg_out_of_range_dpi_is_omitted_with_warning() {
        let mut s = pages_with_a_box(1); // 100 x 50 pt

        // Above JFIF max (1 pt exported at 1200 px -> 86400 ppi).
        let hi = s.execute("file.exportJpeg", &json!({"area": [0, 0, 1, 1], "width": 1200})).unwrap();
        let hi_jpg = base64_decode(hi["images"][0]["base64"].as_str().unwrap());
        assert_eq!((hi["images"][0]["width"].as_u64(), hi["images"][0]["height"].as_u64()), (Some(1200), Some(1200)));
        assert!(designcraft_images::raster_resolution(&hi_jpg).is_none(), "out-of-range high DPI must not be silently clamped to 65535");
        let hi_warnings = hi["warnings"].as_array().unwrap();
        assert!(hi_warnings.iter().any(|w| w.as_str().is_some_and(|m| m.contains("omitted"))), "expected DPI warning: {hi_warnings:?}");

        // Below JFIF min (100 pt page exported at 1 px wide -> 0.72 ppi).
        let lo = s.execute("file.exportJpeg", &json!({"width": 1})).unwrap();
        let lo_jpg = base64_decode(lo["images"][0]["base64"].as_str().unwrap());
        assert_eq!(lo["images"][0]["width"].as_u64(), Some(1));
        assert!(designcraft_images::raster_resolution(&lo_jpg).is_none(), "out-of-range low DPI must be omitted");
        let lo_warnings = lo["warnings"].as_array().unwrap();
        assert!(lo_warnings.iter().any(|w| w.as_str().is_some_and(|m| m.contains("omitted"))), "expected DPI warning: {lo_warnings:?}");
    }
}
