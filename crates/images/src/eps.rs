//! EPS: a placed EPS is drawn from its PostScript. [`eps_pdf`] runs the program through
//! craft-ps's interpreter and gives a one-page PDF of its bounding box, which the renderer and the
//! PDF export draw as they draw a placed PDF (vectors stay vectors, CMYK and spot colours stay).
//! An EPS whose program can't be run shows (and prints) through a proxy ([`eps_proxy`]): the
//! file's TIFF preview when it has one that decodes, else the rectangles of a simple one drawn
//! here (QR codes written by drawing applications), else a placeholder the size of its bounding
//! box.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The PostScript section and the TIFF preview (DOS EPS), read by craft-eps.
fn sections(bytes: &[u8]) -> (&[u8], Option<&[u8]>) {
    craft_eps::sections(bytes).map_or((&[][..], None), |parts| (parts.postscript, parts.tiff))
}

/// The bounding box in points: (x0, y0, x1, y1), the high-resolution one when given.
pub fn bounding_box(bytes: &[u8]) -> Option<[f64; 4]> {
    craft_ps::read::bounding_box(craft_ps::read::postscript_section(bytes))
}

/// Natural EPS dimensions in points. Bound sizes before fitting or allocating a proxy:
/// sub-thousandth-point artwork and dimensions over 20,000 points aren't usable layouts.
pub fn eps_size(bytes: &[u8]) -> Option<(f64, f64)> {
    let bb = bounding_box(bytes)?;
    let (w, h) = (bb[2] - bb[0], bb[3] - bb[1]);
    ((0.001..=20_000.0).contains(&w) && (0.001..=20_000.0).contains(&h)).then_some((w, h))
}

pub(crate) fn preview(bytes: &[u8]) -> Option<(&[u8], (u32, u32))> {
    let (_, tiff) = sections(bytes);
    let tiff = tiff?;
    let (w, h) = crate::pixel_size(tiff)?;
    // Match the decoder's allocation budget, including conversion to RGBA.
    (w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 256 * 1024 * 1024 / 4).then_some((tiff, (w, h)))
}

/// The TIFF preview when it decodes: the one the proxy shows.
fn decodable_preview(bytes: &[u8]) -> Option<(&[u8], (u32, u32))> {
    preview(bytes).filter(|(tiff, _)| crate::decode_rgba(tiff).is_some())
}

/// Proxy pixel dimensions, without encoding the placeholder just to read its size. A preview that
/// doesn't decode isn't drawn, so its size isn't the proxy's.
pub fn eps_pixel_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let size = eps_size(bytes)?;
    Some(decodable_preview(bytes).map_or_else(|| placeholder_pixels(size), |(_, px)| px))
}

/// The placeholder's pixel size for an EPS of `(w, h)` points: 2 pixels per point, each side
/// within 2 to 4000 pixels.
fn placeholder_pixels((w, h): (f64, f64)) -> (u32, u32) {
    ((w * 2.0).round().clamp(2.0, 4000.0) as u32, (h * 2.0).round().clamp(2.0, 4000.0) as u32)
}

/// A browser-readable EPS preview. Keep the original TIFF for print exports (CMYK inks),
/// but HTML and EPUB need PNG rather than a TIFF data URI or a mislabeled .png file.
pub fn eps_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let (proxy, _) = eps_proxy(bytes)?;
    if proxy.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(proxy);
    }
    let rgba = crate::decode_rgba(&proxy)?;
    encode_png(rgba)
}

/// What an EPS proxy shows ([`eps_proxy_with_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EpsProxyKind {
    /// The file's TIFF preview.
    Preview,
    /// The rectangles of a simple program, drawn here.
    Rectangles,
    /// A grey placeholder with a cross.
    Placeholder,
}

/// The proxy for a placed EPS whose PostScript can't be drawn: (image bytes, its size in points).
/// The TIFF preview when it has one that decodes, else the rectangles of a simple program, else a
/// light grey placeholder with a cross at 2 pixels per point.
pub fn eps_proxy(bytes: &[u8]) -> Option<(Vec<u8>, (f64, f64))> {
    eps_proxy_with_kind(bytes).map(|(proxy, size, _)| (proxy, size))
}

/// [`eps_proxy`] and what it shows.
pub fn eps_proxy_with_kind(bytes: &[u8]) -> Option<(Vec<u8>, (f64, f64), EpsProxyKind)> {
    let (w, h) = eps_size(bytes)?;
    // A preview that doesn't decode would draw nothing at all: the placeholder says more.
    if let Some((tiff, _)) = decodable_preview(bytes) {
        return Some((tiff.to_vec(), (w, h), EpsProxyKind::Preview));
    }
    // Simple PostScript drawn here: QR codes are coloured rectangles only.
    if let Some(bb) = bounding_box(bytes)
        && let Some(png) = render_rectangles(sections(bytes).0, bb)
    {
        return Some((png, (w, h), EpsProxyKind::Rectangles));
    }
    let (pw, ph) = placeholder_pixels((w, h));
    let mut img = image::RgbaImage::from_pixel(pw, ph, image::Rgba([228, 228, 228, 255]));
    // Diagonals and a border mark it as a stand-in.
    let n = pw.max(ph);
    for i in 0..n {
        let (x, y) = ((i as f64 / n as f64 * pw as f64) as u32, (i as f64 / n as f64 * ph as f64) as u32);
        for (px, py) in [(x, y), (x, ph - 1 - y.min(ph - 1))] {
            img.put_pixel(px.min(pw - 1), py.min(ph - 1), image::Rgba([150, 150, 150, 255]));
        }
    }
    for x in 0..pw {
        img.put_pixel(x, 0, image::Rgba([150, 150, 150, 255]));
        img.put_pixel(x, ph - 1, image::Rgba([150, 150, 150, 255]));
    }
    for y in 0..ph {
        img.put_pixel(0, y, image::Rgba([150, 150, 150, 255]));
        img.put_pixel(pw - 1, y, image::Rgba([150, 150, 150, 255]));
    }
    Some((encode_png(img)?, (w, h), EpsProxyKind::Placeholder))
}

/// An EPS drawn from its PostScript ([`eps_pdf`]).
#[derive(Debug)]
pub struct EpsPdf {
    /// A one-page PDF the size of the bounding box.
    pub pdf: Arc<Vec<u8>>,
    /// What the program asked for that wasn't drawn, in the interpreter's words.
    pub warnings: Vec<String>,
    /// Fonts the EPS doesn't embed, whose text was drawn in a bundled stand-in.
    pub stand_in_fonts: Vec<String>,
}

/// Converted EPS files kept, and the most PDF bytes they hold together.
const PDF_CACHE_ENTRIES: usize = 64;
const PDF_CACHE_BYTES: usize = 256 << 20;

/// A conversion, done or under way.
type Conversion = Arc<OnceLock<Result<Arc<EpsPdf>, String>>>;

/// The SHA-256 of an EPS file's bytes: equal keys mean equal files.
type ContentKey = [u8; 32];

/// Conversions by content, and their keys from least to most recently used.
#[derive(Default)]
struct PdfCache {
    map: HashMap<ContentKey, Conversion>,
    order: VecDeque<ContentKey>,
}

fn pdf_cache() -> &'static Mutex<PdfCache> {
    static CACHE: OnceLock<Mutex<PdfCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// The EPS run through its PostScript with craft-ps's default limits, as a one-page PDF and the
/// interpreter's warnings. Remembered by content, so the screen, thumbnails and every export
/// convert an EPS once; a caller that asks while another converts the same file waits for that
/// conversion. `Err` says why it can't be drawn: callers fall back to [`eps_proxy`].
pub fn eps_pdf(bytes: &[u8]) -> Result<Arc<EpsPdf>, String> {
    use sha2::Digest;
    let key: ContentKey = sha2::Sha256::digest(bytes).into();
    let lock = || pdf_cache().lock().unwrap_or_else(PoisonError::into_inner);
    let slot = {
        let mut c = lock();
        c.order.retain(|k| *k != key);
        c.order.push_back(key);
        c.map.entry(key).or_default().clone()
    };
    // Convert outside the lock: other EPS files keep drawing meanwhile.
    let result = slot.get_or_init(|| convert(bytes)).clone();
    let mut c = lock();
    // Most recent again: other conversions may have finished while this one ran.
    c.order.retain(|k| *k != key);
    if c.map.contains_key(&key) {
        c.order.push_back(key);
    }
    let held = |slot: &Conversion| slot.get().and_then(|r| r.as_ref().ok()).map_or(0, |p| p.pdf.len());
    let mut bytes_held: usize = c.map.values().map(held).sum();
    // Evict the oldest finished conversions; one still running stays, so a caller for the same
    // file waits for it rather than converting again.
    while c.order.len() > PDF_CACHE_ENTRIES || bytes_held > PDF_CACHE_BYTES {
        let map = &c.map;
        let Some(i) = c.order.iter().position(|k| *k != key && map.get(k).is_none_or(|slot| slot.get().is_some())) else { break };
        if let Some(oldest) = c.order.remove(i)
            && let Some(slot) = c.map.remove(&oldest)
        {
            bytes_held = bytes_held.saturating_sub(held(&slot));
        }
    }
    result
}

/// Runs the PostScript once, recording the fonts the interpreter asked a stand-in for.
fn convert(bytes: &[u8]) -> Result<Arc<EpsPdf>, String> {
    // craft-ps widens a side under 1 pt to 1 pt without scaling the artwork, which would draw it
    // squeezed.
    if let Some([x0, y0, x1, y1]) = bounding_box(bytes)
        && (x1 - x0 < 1.0 || y1 - y0 < 1.0)
    {
        return Err("is smaller than 1 pt on a side".to_string());
    }
    ASKED_FONTS.with(|f| f.borrow_mut().clear());
    let limits = craft_ps::read::Limits { fallback_font: Some(stand_in_font), ..craft_ps::read::Limits::default() };
    let converted = craft_ps::read::eps_to_pdf(bytes, limits);
    let asked = ASKED_FONTS.with(|f| std::mem::take(&mut *f.borrow_mut()));
    let converted = converted?;
    if let Some(symbolic) = asked.iter().find(|n| is_symbolic(n)) {
        return Err(format!("uses the font {symbolic}, which it doesn't embed and which has no stand-in"));
    }
    if paints_nothing(&converted) {
        return Err("paints nothing".to_string());
    }
    Ok(Arc::new(EpsPdf { pdf: Arc::new(converted.pdf), warnings: converted.warnings, stand_in_fonts: asked }))
}

/// Whether a program that ran without error painted nothing (an EPS that only carries comments,
/// or whose body is guarded by `stopped`): craft-ps gives such a run as an empty page, which
/// would show instead of the preview. Its page is the same bytes as that of an EPS of the same
/// bounding box with no program.
fn paints_nothing(converted: &craft_ps::read::Converted) -> bool {
    let [x0, y0, x1, y1] = converted.bbox;
    let blank = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%HiResBoundingBox: {x0} {y0} {x1} {y1}\n%%EndComments\n%%EOF\n");
    craft_ps::read::eps_to_pdf(blank.as_bytes(), craft_ps::read::Limits::default())
        .is_ok_and(|blank| blank.bbox == converted.bbox && blank.pdf == converted.pdf)
}

thread_local! {
    /// Font names `stand_in_font` was asked for during the conversion on this thread.
    static ASKED_FONTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Fonts whose glyphs aren't Latin letters: the stand-ins' encoding would draw the wrong ones.
/// Names are matched by their start, so a suffix (`Wingdings2`, `ZapfDingbatsITC`,
/// `Webdings-Regular`) or a subset tag (`ABCDEF+Symbol`) doesn't hide them.
fn is_symbolic(name: &str) -> bool {
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    };
    let n = name.to_ascii_lowercase();
    ["symbol", "zapfdingbats", "dingbats", "wingdings", "webdings", "mt-extra", "mtextra"].iter().any(|prefix| n.starts_with(prefix))
}

/// A bundled font for a font the EPS doesn't embed: the serif for serif-looking names, else the
/// sans, so that text still draws. "Roman" isn't a hint, as it is the regular-weight suffix of
/// sans families too (`HelveticaNeue-Roman`); Century Gothic is a sans.
fn stand_in_font(name: &[u8]) -> Option<&'static [u8]> {
    let shown = String::from_utf8_lossy(name).into_owned();
    ASKED_FONTS.with(|f| {
        let mut f = f.borrow_mut();
        if !f.contains(&shown) {
            f.push(shown.clone());
        }
    });
    if is_symbolic(&shown) {
        return None;
    }
    let name = shown.to_ascii_lowercase();
    let serif = ["times", "serif", "georgia", "garamond", "minion", "palatino", "bookman", "century", "caslon", "baskerville", "didot", "bodoni"]
        .iter()
        .any(|hint| name.contains(hint))
        && !name.contains("sans")
        && !name.contains("gothic");
    Some(designcraft_fonts::stand_in_regular(serif))
}

fn encode_png(img: image::RgbaImage) -> Option<Vec<u8>> {
    let (width, height) = img.dimensions();
    let image = craft_image_codecs::Image::from_u8(width, height, craft_image_codecs::ChannelLayout::Rgba, img.into_raw()).ok()?;
    craft_image_codecs::encode(&image, craft_image_codecs::Format::Png, &Default::default()).ok()
}

/// Pixels per point for rendered EPS (a QR code's modules stay crisp when scaled up on screen).
const RENDER_SCALE: f64 = 8.0;
/// The most pixels painted, in multiples of the image's area (overlapping rectangles repaint).
const MAX_PAINT_AREAS: u64 = 4;

/// Rasterize rectangles read by craft-eps; unsupported PostScript keeps the placeholder.
fn render_rectangles(ps: &[u8], bb: [f64; 4]) -> Option<Vec<u8>> {
    let rectangles = craft_eps::simple_rectangles(ps)?;
    let (w, h) = (bb[2] - bb[0], bb[3] - bb[1]);
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let scale = RENDER_SCALE.min(4000.0 / w.max(h));
    let (pw, ph) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
    let mut img = image::RgbaImage::from_pixel(pw, ph, image::Rgba([0, 0, 0, 0]));
    let mut painted = 0u64;
    let paint_budget = u64::from(pw) * u64::from(ph) * MAX_PAINT_AREAS;
    for rect in rectangles {
        let (x0, x1) = ((rect.x - bb[0]) * scale, (rect.x + rect.width - bb[0]) * scale);
        let (y0, y1) = ((bb[3] - (rect.y + rect.height)) * scale, (bb[3] - rect.y) * scale);
        let px = |a: f64, b: f64, max: u32| {
            let (lo, hi) = (a.min(b).round().max(0.0), a.max(b).round().min(max as f64));
            (lo as u32, hi.max(lo) as u32)
        };
        let ((xa, xb), (ya, yb)) = (px(x0, x1, pw), px(y0, y1, ph));
        painted = painted.saturating_add(u64::from(xb - xa) * u64::from(yb - ya));
        if painted > paint_budget {
            return None;
        }
        for y in ya..yb {
            for x in xa..xb {
                img.put_pixel(x, y, image::Rgba(rect.color));
            }
        }
    }
    encode_png(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eps_rejects_unsafe_bounds_and_accepts_trailer_bounds() {
        for bounds in ["0 0 1e-320 1e-320", "0 0 1e308 1e308", "0 0 inf 10"] {
            let eps = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: {bounds}\n%%EOF\n");
            assert!(eps_proxy(eps.as_bytes()).is_none(), "{bounds}");
        }
        let mut eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n".to_vec();
        eps.extend(vec![b' '; 70_000]);
        eps.extend(b"\n%%Trailer\n%%BoundingBox: 0 0 20 10\n%%EOF\n");
        assert_eq!(eps_proxy(&eps).unwrap().1, (20.0, 10.0));
    }

    #[test]
    fn eps_nested_document_bounds_do_not_override_outer_artwork() {
        for (deferred, padding, child_padding) in [(false, 0, 0), (false, 8_000, 0), (true, 8_000, 0), (true, 0, 8_000)] {
            let mut eps =
                format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: {}\n%%EndComments\n", if deferred { "(atend)" } else { "0 0 100 50" }).into_bytes();
            eps.extend(b"% padding\n".repeat(padding));
            eps.extend(b"%%BeginDocument: child.eps\n%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n%%EndComments\n");
            eps.extend(b"% child padding\n".repeat(child_padding));
            eps.extend(b"%%Trailer\n%%BoundingBox: 0 0 10 20\n%%HiResBoundingBox: 0 0 10 20\n%%EOF\n%%EndDocument\n");
            if deferred {
                eps.extend(b"%%Trailer\n%%BoundingBox: 0 0 100 50\n");
            }
            eps.extend(b"%%EOF\n");
            assert_eq!(eps_size(&eps), Some((100.0, 50.0)), "deferred={deferred}, padding={padding}, child_padding={child_padding}");
        }
        let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: (atend)\n%%HiResBoundingBox: (atend)\n%%EndComments\nnewpath\n%%Trailer\n%%BoundingBox: 0 0 101 51\n%%HiResBoundingBox: 0 0 100.5 50.25\n%%EOF\n";
        assert_eq!(eps_size(eps), Some((100.5, 50.25)));
    }

    #[test]
    fn simple_rectangle_eps_is_drawn_like_a_qr_code() {
        // As InDesign writes QR codes: a procedure for rectfill, a colour, then modules.
        let eps = b"%!PS-Adobe-3.1 EPSF-3.0\n%%BoundingBox: 0 0 4 4\n%%EndComments\n/rf { rectfill } bind def\n0 0 0 1 setcmykcolor\n0 2 2 2 rf\n2 0 2 2 rf\n%%EOF\n";
        let (png, size) = eps_proxy(eps).unwrap();
        assert_eq!(size, (4.0, 4.0));
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (32, 32), "8 pixels per point");
        // PostScript y runs up: (0, 2)–(2, 4) is the image's top left.
        assert_eq!(img.get_pixel(4, 4).0, [0, 0, 0, 255]);
        assert_eq!(img.get_pixel(28, 28).0, [0, 0, 0, 255]);
        assert_eq!(img.get_pixel(28, 4).0[3], 0, "undrawn stays transparent");
        assert_eq!(img.get_pixel(4, 28).0[3], 0);
        // Anything else (here a path) keeps the placeholder.
        let curve = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 4 4\n0 0 moveto 4 4 lineto stroke\n%%EOF\n";
        let (png, _) = eps_proxy(curve).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(2, 4).0, [228, 228, 228, 255]);
    }

    /// The colour at pixel (x, y) of a drawn simple EPS (8 pixels per point).
    fn drawn(eps: &[u8], x: u32, y: u32) -> [u8; 4] {
        let (png, _) = eps_proxy(eps).unwrap();
        image::load_from_memory(&png).unwrap().to_rgba8().get_pixel(x, y).0
    }

    #[test]
    fn gsave_grestore_pop_and_cr_line_ends_in_simple_eps() {
        // `\r`-only lines; red inside gsave/grestore, black again after; `pop` drops the 7.
        let eps = b"%!PS-Adobe-3.1 EPSF-3.0\r%%BoundingBox: 0 0 4 4\r/rf { rectfill } bind def\r0 0 0 1 setcmykcolor\rgsave 1 0 0 setrgbcolor 0 2 2 2 7 pop rf grestore\r2 0 2 2 rf\r%%EOF\r";
        assert_eq!(drawn(eps, 4, 4), [255, 0, 0, 255], "top left: red");
        assert_eq!(drawn(eps, 28, 28), [0, 0, 0, 255], "bottom right: the colour from before gsave");
        assert_eq!(drawn(eps, 28, 4)[3], 0, "top right: nothing (pop removed the extra operand)");
        // Unbounded nesting isn't drawn.
        let deep = format!("{} 0 0 2 2 rectfill", "gsave ".repeat(craft_eps::MAX_SIMPLE_RECTANGLE_SAVE_DEPTH + 1));
        assert_eq!(render_rectangles(deep.as_bytes(), [0.0, 0.0, 4.0, 4.0]), None);
    }

    #[test]
    fn a_huge_token_stream_on_one_line_is_refused() {
        // One line of more operands than the token limit, then a rectangle.
        let ps = format!("{}\n0 0 2 2 rectfill\n", "0 ".repeat(craft_eps::MAX_SIMPLE_RECTANGLE_TOKENS));
        assert_eq!(render_rectangles(ps.as_bytes(), [0.0, 0.0, 4.0, 4.0]), None);
        let ps = format!("{}\n0 0 2 2 rectfill\n", "0 ".repeat(1000));
        assert!(render_rectangles(ps.as_bytes(), [0.0, 0.0, 4.0, 4.0]).is_some(), "under the limit it is drawn");
    }

    #[test]
    fn eps_bounding_box_and_proxies() {
        let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 50\n%%HiResBoundingBox: 0 0 100.5 50.25\nnewpath\n%%EOF\n";
        assert!(craft_eps::is_eps(eps));
        assert_eq!(bounding_box(eps), Some([0.0, 0.0, 100.5, 50.25]));
        let (png, size) = eps_proxy(eps).unwrap();
        assert_eq!(size, (100.5, 50.25));
        assert_eq!(crate::pixel_size(&png), Some((201, 101)));
        // DOS EPS with a TIFF preview: the preview is the proxy.
        let mut tiff = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(10, 5, image::Rgba([255, 0, 0, 255])))
            .write_to(&mut std::io::Cursor::new(&mut tiff), image::ImageFormat::Tiff)
            .unwrap();
        let mut dos = vec![0xC5, 0xD0, 0xD3, 0xC6];
        let ps_off = 30usize;
        let tiff_off = ps_off + eps.len();
        for v in [ps_off, eps.len(), 0, 0, tiff_off, tiff.len()] {
            dos.extend((v as u32).to_le_bytes());
        }
        dos.extend([0xFF, 0xFF]);
        dos.extend_from_slice(eps);
        dos.extend_from_slice(&tiff);
        assert!(craft_eps::is_eps(&dos));
        let (p, size) = eps_proxy(&dos).unwrap();
        assert_eq!(size, (100.5, 50.25));
        assert_eq!(crate::pixel_size(&p), Some((10, 5)));
        assert!(!craft_eps::is_eps(b"%!PS-Adobe-3.0\nnot encapsulated"));
    }

    #[test]
    fn dos_eps_wmf_only_is_not_read_as_tiff() {
        let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 50\nnewpath\n%%EOF\n";
        let wmf = b"WMFDATA!";
        let mut dos = vec![0xC5, 0xD0, 0xD3, 0xC6];
        let ps_off = 30usize;
        let wmf_off = ps_off + eps.len();
        for v in [ps_off, eps.len(), wmf_off, wmf.len(), 0, 0] {
            dos.extend((v as u32).to_le_bytes());
        }
        dos.extend([0xFF, 0xFF]);
        dos.extend_from_slice(eps);
        dos.extend_from_slice(wmf);
        assert!(craft_eps::is_eps(&dos));
        // The WMF bytes are not a TIFF preview.
        assert!(sections(&dos).1.is_none());
        // The PostScript section still parses, and the proxy is the no-preview placeholder.
        assert_eq!(bounding_box(&dos), Some([0.0, 0.0, 100.0, 50.0]));
        let (png, size) = eps_proxy(&dos).unwrap();
        assert_eq!(size, (100.0, 50.0));
        assert_eq!(crate::pixel_size(&png), Some((200, 100)));
    }

    #[test]
    fn eps_bounding_box_rejects_nonfinite_sizes() {
        let bb = |line: &str| bounding_box(format!("%!PS-Adobe-3.0 EPSF-3.0\n{line}\n").as_bytes());
        assert_eq!(bb("%%BoundingBox: 0 0 100 50"), Some([0.0, 0.0, 100.0, 50.0]));
        assert_eq!(bb("%%BoundingBox: 0 0 inf 50"), None);
        assert_eq!(bb("%%BoundingBox: -inf 0 100 50"), None);
        assert_eq!(bb("%%BoundingBox: -1e308 0 1e308 50"), None);
        assert_eq!(bb("%%BoundingBox: 100 50 0 0"), None);
        // A bad high-resolution box falls back to the plain one.
        assert_eq!(bb("%%HiResBoundingBox: 0 0 inf inf\n%%BoundingBox: 0 0 10 20"), Some([0.0, 0.0, 10.0, 20.0]));
    }

    /// Symbol text would draw as Latin letters in a stand-in, so such an EPS draws from its proxy;
    /// other unembedded fonts draw in a stand-in and are reported.
    #[test]
    fn unembedded_fonts_are_reported_and_symbolic_ones_refused() {
        let eps = |font: &str| {
            format!(
                "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 40\n%%EndComments\n/{font} findfont 24 scalefont setfont 5 5 moveto (a) show\n%%EOF\n"
            )
        };
        let err = eps_pdf(eps("Symbol").as_bytes()).unwrap_err();
        assert!(err.contains("Symbol"), "{err}");
        assert!(eps_pdf(eps("ZapfDingbats").as_bytes()).is_err());
        let ok = eps_pdf(eps("Helvetica").as_bytes()).unwrap();
        assert!(ok.stand_in_fonts.iter().any(|f| f == "Helvetica"), "{:?}", ok.stand_in_fonts);
        assert!(ok.warnings.is_empty(), "a stand-in is not something left undrawn: {:?}", ok.warnings);
        for font in ["Wingdings-Regular", "Wingdings2", "ZapfDingbatsITC", "Webdings-Regular", "MT-Extra", "ABCDEF+Symbol"] {
            assert!(eps_pdf(eps(font).as_bytes()).is_err(), "{font}");
        }
    }

    /// "Roman" is the regular weight of sans families too, and Century Gothic is a sans.
    #[test]
    fn sans_names_with_roman_or_century_get_the_sans_stand_in() {
        let sans = designcraft_fonts::stand_in_regular(false);
        for name in ["HelveticaNeue-Roman", "Univers-Roman", "Avenir-Roman", "CenturyGothic"] {
            assert_eq!(stand_in_font(name.as_bytes()), Some(sans), "{name}");
        }
        let serif = designcraft_fonts::stand_in_regular(true);
        for name in ["Times-Roman", "TimesNewRomanPSMT", "Century-Regular"] {
            assert_eq!(stand_in_font(name.as_bytes()), Some(serif), "{name}");
        }
    }

    /// A program that runs cleanly but paints nothing (comments only, a body guarded by
    /// `stopped`) draws from the preview, not as an empty page.
    #[test]
    fn an_eps_that_paints_nothing_is_not_converted() {
        let eps = |body: &str| format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 40\n%%EndComments\n{body}\n%%EOF\n");
        for body in ["% only comments", "{ 1 0 div 5 5 20 20 rectfill } stopped pop"] {
            assert!(eps_pdf(eps(body).as_bytes()).is_err(), "{body}");
        }
        assert!(eps_pdf(eps("5 5 20 20 rectfill").as_bytes()).is_ok());
    }

    /// The pixel size is that of the proxy drawn: a preview that doesn't decode isn't it.
    #[test]
    fn the_pixel_size_ignores_a_preview_that_does_not_decode() {
        let ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 40\n%%EndComments\n1 0 div\n%%EOF\n";
        // A TIFF whose header reads (30 x 30 pixels) but whose single strip lies past the end.
        let mut tiff = Vec::new();
        image::RgbImage::new(30, 30).write_to(&mut std::io::Cursor::new(&mut tiff), image::ImageFormat::Tiff).unwrap();
        let ifd = u32::from_le_bytes(tiff[4..8].try_into().unwrap()) as usize;
        let entries = u16::from_le_bytes([tiff[ifd], tiff[ifd + 1]]) as usize;
        let strip = (0..entries).map(|i| ifd + 2 + i * 12).find(|&e| u16::from_le_bytes([tiff[e], tiff[e + 1]]) == 273).expect("StripOffsets");
        tiff[strip + 8..strip + 12].copy_from_slice(&0x7FFF_FF00u32.to_le_bytes());
        let mut bytes = vec![0xC5, 0xD0, 0xD3, 0xC6];
        let (ps_at, tiff_at) = (30u32, 30 + ps.len() as u32);
        for n in [ps_at, ps.len() as u32, 0, 0, tiff_at, tiff.len() as u32] {
            bytes.extend(n.to_le_bytes());
        }
        bytes.extend([0xFF, 0xFF]);
        bytes.extend(ps);
        bytes.extend(&tiff);
        assert_eq!(preview(&bytes).map(|p| p.1), Some((30, 30)), "the header reads");
        assert!(crate::decode_rgba(preview(&bytes).unwrap().0).is_none(), "the data doesn't");
        assert_eq!(eps_pixel_size(&bytes), Some((200, 80)));
    }

    /// craft-ps widens a side under 1 pt without scaling the artwork, so such an EPS draws from its
    /// proxy instead of squeezed.
    #[test]
    fn an_eps_under_one_point_wide_is_not_converted() {
        let eps =
            b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 1 100\n%%HiResBoundingBox: 0 0 0.25 100\n%%EndComments\n0 0 0.25 100 rectfill\n%%EOF\n";
        let err = eps_pdf(eps).unwrap_err();
        assert!(err.contains("1 pt"), "{err}");
    }
}
