//! `file.exportPng` and `file.exportJpeg`: pages or spreads as image files, one file each.

use designcraft_render::ImageColor;

use super::formats::write_file;
use super::hidden::{with_skipped, without_hidden};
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

/// One image: a page, or all the pages of a spread.
struct Target {
    /// The pages it shows (0-based, document order).
    pages: Vec<usize>,
    /// The spread, for an image of the spread.
    spread: Option<usize>,
}

impl Target {
    /// The page number, or the first and last of the pages of a spread (`2-3`).
    fn label(&self) -> String {
        match (self.pages.first(), self.pages.last()) {
            (Some(a), Some(b)) if a != b => format!("{}-{}", a + 1, b + 1),
            (Some(a), _) => (a + 1).to_string(),
            _ => 1.to_string(),
        }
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

/// `file.exportPng`: each page (or spread) as its own PNG, optionally with a transparent
/// background (#1581).
///
/// Transparent means no canvas fill *and* no paper fill: paper is what makes a page opaque, so a
/// transparent export leaves the alpha of whatever the artwork draws.
pub(super) fn export_png(s: &mut Session, p: &Value) -> Result<Value> {
    export_images(s, p, "file.exportPng", Kind::Png)
}

/// `file.exportJpeg`: each page (or spread) as its own JPEG, at a quality and in a colour space
/// (RGB, CMYK or grey) of the caller's choice.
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
    ppi: f64,
    quality: u8,
    color: ImageColor,
    transparent: bool,
    bleed: bool,
    path: Option<String>,
    /// How many of the pages asked for are left out, on hidden spreads.
    skipped: usize,
}

fn plan(s: &Session, p: &Value, id: &str, kind: Kind) -> Result<Plan> {
    let p = &super::settings::page_numbering(s, id, p)?;
    let st = s.doc()?;
    let count = st.doc.page_count();
    let (pages, skipped) = without_hidden(id, &st.doc, pages_param(id, p, count)?)?;
    let pages = pages.unwrap_or_else(|| (0..count).collect());
    if pages.is_empty() {
        return Err(bad(id, "no pages to export"));
    }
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
    let (transparent, bleed, spreads) = (flag(id, p, "transparent")?, flag(id, p, "bleed")?, flag(id, p, "spreads")?);
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        // A path ending in a separator, `.` or `..` names a folder: `Path` ignores that part, so the files would land
        // beside it.
        Some(Value::String(v)) if !v.trim().is_empty() && !names_a_folder(v) => Some(v.clone()),
        Some(v) => return Err(bad(id, format!("path must be a file name, not {v}"))),
    };

    let targets: Vec<Target> = if spreads {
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
        by_spread.into_iter().map(|(si, pages)| Target { pages, spread: Some(si) }).collect()
    } else {
        pages.iter().map(|&abs| Target { pages: vec![abs], spread: None }).collect()
    };
    Ok(Plan { targets, ppi, quality, color, transparent, bleed, path, skipped })
}

/// The labels (`3`, `2-3`) the images of an export of `p` are numbered by, once its options are
/// checked: the same refusals as running `file.exportPng` (`png`) or `file.exportJpeg`, and
/// nothing is rendered or written. With several images, [`file_name`] puts each label into the
/// file's name.
pub fn image_labels(s: &Session, png: bool, p: &Value) -> Result<Vec<String>> {
    let (id, kind) = if png { ("file.exportPng", Kind::Png) } else { ("file.exportJpeg", Kind::Jpeg) };
    Ok(plan(s, p, id, kind)?.targets.iter().map(Target::label).collect())
}

fn export_images(s: &mut Session, p: &Value, id: &str, kind: Kind) -> Result<Value> {
    let st = s.doc()?;
    let Plan { targets, ppi, quality, color, transparent, bleed, path, skipped } = plan(s, p, id, kind)?;

    let scale = ppi / 72.0;
    // Paper is artwork: a transparent background means not drawing it either, or every page would
    // be an opaque rectangle of paper colour.
    let opts = designcraft_render::RenderOptions {
        printing_only: true,
        rich_black: s.prefs.rich_black_output,
        paper: !transparent,
        background: (!transparent).then_some([255, 255, 255, 255]),
        ..Default::default()
    };
    let shown: Vec<usize> = targets.iter().flat_map(|t| t.pages.iter().copied()).collect();
    let mut warnings = crate::cmd::preflight::overset_warnings(s, Some(&shown));
    warnings.extend(crate::cmd::preflight::missing_glyph_warnings(s, Some(&shown)));

    let mut renderer = designcraft_render::Renderer::new();
    let mut omitted_svgs = Vec::new();
    let mut out = Vec::new();
    let mut inline = 0;
    let numbered = targets.len() > 1;
    for t in &targets {
        let made = (|| -> Result<Value> {
            let first = t.pages.first().copied().unwrap_or_default();
            let label = t.label();
            // The rendered pixels are let go once encoded, before the file is written or turned
            // into base64, so an image never holds both at once.
            let (width, height, bytes) = {
                let img = match t.spread {
                    Some(si) => renderer.render_spread_on(&st.doc, &s.cache, si, scale, bleed, &opts),
                    None => renderer.render_page_on(&st.doc, &s.cache, first, scale, bleed, &opts),
                }
                .ok_or_else(|| bad(id, format!("page {label} is too large to render at {ppi} ppi")))?;
                for &aid in renderer.omitted_svg_assets() {
                    if !omitted_svgs.contains(&aid) {
                        omitted_svgs.push(aid);
                    }
                }
                let bytes = match kind {
                    Kind::Png => img.to_png_as(color, Some(ppi)),
                    Kind::Jpeg => img.to_jpeg_as(quality, color, Some(ppi), &designcraft_color::cms::for_document(&st.doc.color_profiles)),
                }
                .map_err(|e| bad(id, format!("page {label}: {e}")))?;
                (img.width, img.height, bytes)
            };
            let pages: Vec<usize> = t.pages.iter().map(|p| p + 1).collect();
            match &path {
                Some(path) => {
                    let file = file_name(path, &label, numbered);
                    // Through the helper, which says there is no file system on the web.
                    write_file(&file, &bytes)?;
                    Ok(json!({"path": file, "page": first + 1, "pages": pages, "bytes": bytes.len(), "width": width, "height": height}))
                }
                None => {
                    // Before keeping it: an export with no path holds every image's base64 at once.
                    inline = inline_total(id, inline, bytes.len(), MAX_INLINE_BYTES)?;
                    Ok(json!({
                        "page": first + 1, "pages": pages, "base64": crate::cmd::file::base64_encode(&bytes),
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
    for aid in omitted_svgs {
        if let Some(asset) = st.doc.assets.get(&aid) {
            let w = format!("{}: {}", asset.name, designcraft_images::OMITTED_SVG_IMAGES_WARNING);
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    let key = if path.is_some() { "files" } else { "images" };
    Ok(with_skipped(json!({key: out, "pages": shown.len(), "warnings": warnings}), skipped))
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

    #[test]
    fn image_exports_warn_when_a_placed_svg_omits_nested_svgs() {
        let b64 = |bytes: &[u8]| crate::cmd::file::base64_encode(bytes);
        let child_ok = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="green"/></svg>"#;
        let clean = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="10" height="10" href="data:image/svg+xml;base64,{}"/></svg>"#,
            b64(child_ok.as_bytes())
        );
        let chunk = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">{}</svg>"#, "<g/>".repeat(40_000));
        let chunk_b64 = b64(chunk.as_bytes());
        let over_limit = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><image x="0" width="10" height="10" href="data:image/svg+xml;base64,{chunk_b64}"/><image x="10" width="10" height="10" href="data:image/svg+xml;base64,{chunk_b64}"/><image x="20" width="10" height="10" href="data:image/svg+xml;base64,{chunk_b64}"/></svg>"#
        );

        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 100, "height": 50})).unwrap();
        let placed = s
            .execute("file.place", &json!({"base64": b64(over_limit.as_bytes()), "name": "poster.svg", "spread": 0, "x": 5, "y": 5, "width": 30}))
            .unwrap();
        s.execute("file.place", &json!({"base64": b64(clean.as_bytes()), "name": "clean.svg", "spread": 1, "x": 5, "y": 5, "width": 20})).unwrap();

        let expected = format!("poster.svg: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING);
        let has_warn = |r: &serde_json::Value| r["warnings"].as_array().is_some_and(|w| w.iter().any(|x| x.as_str() == Some(expected.as_str())));

        let page2 = s.execute("file.exportPng", &json!({"pages": [2], "ppi": 72})).unwrap();
        assert!(!has_warn(&page2), "clean page 2 must not warn: {page2}");

        let page1_first = s.execute("file.exportPng", &json!({"pages": [1], "ppi": 72})).unwrap();
        assert!(has_warn(&page1_first), "PNG export must warn on page 1: {page1_first}");

        // Second export hits the decoded image cache and must still report the omitted nested SVG.
        let page1_cached = s.execute("file.exportPng", &json!({"pages": [1], "ppi": 72})).unwrap();
        assert!(has_warn(&page1_cached), "cached PNG export must still warn: {page1_cached}");

        let jpeg = s.execute("file.exportJpeg", &json!({"pages": [1], "ppi": 72})).unwrap();
        assert!(has_warn(&jpeg), "JPEG export must warn on page 1: {jpeg}");

        // A hidden placed SVG is not drawn and must not produce a warning.
        s.execute("object.hide", &json!({"ids": [placed["id"]]})).unwrap();
        let hidden = s.execute("file.exportPng", &json!({"pages": [1], "ppi": 72})).unwrap();
        assert!(!has_warn(&hidden), "hidden SVG must not warn: {hidden}");
    }
}
